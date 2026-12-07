-- Access-rule tests. Run on a throwaway Postgres, in this order:
--   00_local_auth_stub.sql, ../schema.sql, ../schema_2_monthly_payments.sql, this file.
-- Any failed check raises an error; reaching the last line means everything passed.

insert into auth.users values
  ('00000000-0000-0000-0000-00000000000a'), -- Anna
  ('00000000-0000-0000-0000-00000000000b'), -- Ben
  ('00000000-0000-0000-0000-00000000000c'); -- Carl, the outsider

create function pg_temp.act_as(who text) returns void language sql as $$
  select set_config('request.jwt.claim.sub', case who
    when 'anna' then '00000000-0000-0000-0000-00000000000a'
    when 'ben' then '00000000-0000-0000-0000-00000000000b'
    when 'carl' then '00000000-0000-0000-0000-00000000000c'
    else '' end, false);
$$;

-- Runs a statement that must be refused: either an error or zero rows touched.
create function pg_temp.refused(statement text) returns boolean language plpgsql as $$
declare n bigint;
begin
  execute statement;
  get diagnostics n = row_count;
  return n = 0;
exception when others then
  return true;
end $$;

create temp table ids (key text primary key, id uuid);
grant all on ids to authenticated, anon;

set role authenticated;

-- Anna creates a household with a placeholder person "Ben", and her personal space.
select pg_temp.act_as('anna');
insert into ids select 'flat', create_group('Our flat', 'household', 'Anna', array['Ben', ' ']);
insert into ids select 'annas_personal', create_group('Personal', 'personal', 'Anna', '{}');
insert into ids select 'anna', id from members where name = 'Anna' and group_id = (select id from ids where key = 'flat');
insert into ids select 'ben', id from members where name = 'Ben';
insert into ids select 'code', invite_code from groups where id = (select id from ids where key = 'flat');
insert into ids select 'personal_code', invite_code from groups where kind = 'personal';
insert into expenses (group_id, title, ore, category, date, paid_by, split)
  select (select id from ids where key = 'flat'), 'Netto', 30000, 'Groceries', '2026-11-30',
         (select id from ids where key = 'anna'), array[(select id from ids where key = 'anna'), (select id from ids where key = 'ben')];

do $$ begin
  assert (select count(*) from groups) = 2, 'Anna sees her two groups';
  assert (select count(*) from members) = 3, 'blank names are skipped';
  assert pg_temp.refused($q$select create_group('Again', 'personal', 'Anna', '{}')$q$), 'one personal space each';
end $$;

-- Carl has no link: he sees nothing and can change nothing.
select pg_temp.act_as('carl');
do $$ begin
  assert (select count(*) from groups) = 0, 'outsider sees no groups';
  assert (select count(*) from members) = 0, 'outsider sees no members';
  assert (select count(*) from expenses) = 0, 'outsider sees no expenses';
  assert pg_temp.refused(format($q$insert into expenses (group_id, title, ore, category, date, paid_by, split)
    values (%L, 'x', 1, 'Other', '2026-11-30', %L, array[%L::uuid])$q$,
    (select id from ids where key = 'flat'), (select id from ids where key = 'anna'), (select id from ids where key = 'anna'))),
    'outsider cannot add expenses';
  assert pg_temp.refused('delete from expenses'), 'outsider cannot delete expenses';
  assert pg_temp.refused('delete from groups'), 'outsider cannot delete groups';
  assert pg_temp.refused(format($q$insert into members (group_id, name, user_id) values (%L, 'Carl', auth.uid())$q$,
    (select id from ids where key = 'flat'))), 'outsider cannot add himself as a member';
  assert pg_temp.refused(format('select new_invite_code(%L)', (select id from ids where key = 'flat'))), 'outsider cannot replace the invite';
  assert invite_info(gen_random_uuid()) is null, 'a guessed code leads nowhere';
  assert invite_info((select id from ids where key = 'personal_code')) is null, 'personal spaces have no invite';
  assert pg_temp.refused(format('select join_group(%L, null, %L)', (select id from ids where key = 'personal_code'), 'Carl')),
    'nobody can join a personal space';
end $$;

-- Ben opens the invite link, claims the placeholder "Ben", and is then inside.
select pg_temp.act_as('ben');
do $$ declare info json; begin
  info := invite_info((select id from ids where key = 'code'));
  assert info->>'group_name' = 'Our flat' and (info->>'joined')::boolean = false, 'invite shows the group';
  assert info->'open_names'->0->>'name' = 'Ben' and json_array_length(info->'open_names') = 1, 'invite lists unclaimed people only';
  perform join_group((select id from ids where key = 'code'), (select id from ids where key = 'ben'), 'ignored');
  assert (select count(*) from groups) = 1 and (select count(*) from expenses) = 1, 'Ben now sees the household, not Anna''s personal space';
  assert (select count(*) from members) = 2, 'claiming did not add a duplicate person';
  assert join_group((select id from ids where key = 'code'), null, 'Ben again') = (select id from ids where key = 'flat')
    and (select count(*) from members) = 2, 'joining twice changes nothing';
  assert pg_temp.refused('delete from groups'), 'a member who did not create the group cannot delete it';
  assert pg_temp.refused('update groups set created_by = auth.uid()'), 'groups cannot be edited directly';
  assert pg_temp.refused('update members set user_id = null'), 'members cannot be unlinked or hijacked directly';
  assert pg_temp.refused(format($q$insert into members (group_id, name, user_id) values (%L, 'Carl', %L)$q$,
    (select id from ids where key = 'flat'), '00000000-0000-0000-0000-00000000000c')), 'a member cannot link someone else''s account';
  insert into members (group_id, name) values ((select id from ids where key = 'flat'), 'Dorte');
  assert (select count(*) from members) = 3, 'a member can add a person without an account';
end $$;

-- Monthly payments: Ben adds rent that started on 31 January 2024. Every month since is recorded
-- exactly once, and a shorter month uses its last day.
insert into recurring (group_id, title, ore, category, day, next_due, paid_by, split)
  select (select id from ids where key = 'flat'), 'Rent', 800000, 'Housing', 31, '2024-01-31',
         (select id from ids where key = 'anna'), array[(select id from ids where key = 'anna'), (select id from ids where key = 'ben')];
select post_recurring();
do $$ declare n bigint; begin
  n := (select count(*) from expenses where title = 'Rent');
  assert (select count(*) from expenses where title = 'Rent' and date in ('2024-01-31', '2024-02-29', '2024-03-31', '2024-04-30')) = 4,
    'a short month uses its last day and the day does not drift afterwards';
  assert (select max(date) from expenses where title = 'Rent') <= current_date, 'nothing is recorded ahead of time';
  assert (select next_due from recurring) > current_date and (select next_due from recurring) <= current_date + 31,
    'the next payment is within a month';
  perform post_recurring();
  assert (select count(*) from expenses where title = 'Rent') = n, 'running it again records nothing twice';
end $$;

-- Ben replaces the link. Carl holds the old one: it is dead. The new one works.
insert into ids select 'new_code', new_invite_code((select id from ids where key = 'flat'));
select pg_temp.act_as('carl');
do $$ begin
  assert (select count(*) from recurring) = 0, 'outsider sees no monthly payments';
  assert pg_temp.refused(format($q$insert into recurring (group_id, title, ore, category, day, next_due, paid_by, split)
    values (%L, 'x', 1, 'Other', 1, current_date, %L, array[%L::uuid])$q$,
    (select id from ids where key = 'flat'), (select id from ids where key = 'anna'), (select id from ids where key = 'anna'))),
    'outsider cannot add monthly payments';
  assert pg_temp.refused('delete from recurring'), 'outsider cannot stop monthly payments';
  assert pg_temp.refused(format('select join_group(%L, null, %L)', (select id from ids where key = 'code'), 'Carl')), 'the replaced link is dead';
  assert (select count(*) from groups) = 0, 'Carl is still outside';
  assert pg_temp.refused(format('select join_group(%L, null, %L)', (select id from ids where key = 'new_code'), 'Anna')),
    'cannot join under a name that is taken';
  perform join_group((select id from ids where key = 'new_code'), null, 'Carl');
  assert (select count(*) from members) = 4, 'the new link lets Carl in as a new person';
end $$;

-- Signed out: nothing at all.
reset role;
set role anon;
select pg_temp.act_as('nobody');
do $$ begin
  assert pg_temp.refused('select * from groups'), 'signed-out visitors cannot read groups';
  assert pg_temp.refused('select * from expenses'), 'signed-out visitors cannot read expenses';
  assert pg_temp.refused($q$select create_group('x', 'household', 'x', '{}')$q$), 'signed-out visitors cannot create groups';
end $$;
reset role;

-- The creator deletes the group; its people and expenses go with it.
set role authenticated;
select pg_temp.act_as('anna');
delete from groups where id = (select id from ids where key = 'flat');
do $$ begin
  assert (select count(*) from groups) = 1, 'only the personal space is left';
end $$;
reset role;
do $$ begin
  assert (select count(*) from expenses) = 0 and (select count(*) from members) = 1, 'deleting a group removes its people and expenses';
  assert (select count(*) from recurring) = 0, 'deleting a group removes its monthly payments';
end $$;

select 'ALL ACCESS-RULE TESTS PASSED' as result;
