-- Access-rule tests. Run on a throwaway Postgres, in this order:
--   00_local_auth_stub.sql, ../schema.sql, ../schema_2_monthly_payments.sql,
--   ../schema_3_editing_budgets_people.sql, ../schema_4_jobs.sql, this file.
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
  assert pg_temp.refused('update expenses set ore = 1'), 'outsider cannot edit expenses';
  assert pg_temp.refused($q$update members set name = 'x'$q$), 'outsider cannot rename people';
  assert pg_temp.refused(format('select remove_member(%L)', (select id from ids where key = 'ben'))), 'outsider cannot remove people';
  assert pg_temp.refused(format($q$insert into budgets (group_id, category, ore) values (%L, 'Groceries', 1)$q$,
    (select id from ids where key = 'flat'))), 'outsider cannot set budgets';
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

  -- Editing: the amount and an uneven split, but not which group it is in or what kind of entry it is.
  update expenses set ore = 45000, weights = array[2, 1] where title = 'Netto';
  assert (select ore from expenses where title = 'Netto') = 45000, 'a member can edit an expense';
  assert pg_temp.refused('update expenses set weights = array[1]'), 'weights must match the people in the split';
  assert pg_temp.refused('update expenses set weights = array[0, 0]'), 'weights cannot all be zero';
  assert pg_temp.refused('update expenses set settlement = true'), 'an expense cannot be turned into a repayment';
  assert pg_temp.refused(format('update expenses set group_id = %L', (select id from ids where key = 'annas_personal'))),
    'an expense cannot be moved to another group';

  -- People: rename, add a MobilePay number, remove someone who is in no expenses.
  update members set name = 'Dorte H', phone = '+4512345678' where name = 'Dorte';
  assert (select count(*) from members where name = 'Dorte H' and phone = '+4512345678') = 1, 'a member can rename a person';
  assert pg_temp.refused($q$update members set phone = 'call me'$q$), 'a phone number must be digits';
  assert pg_temp.refused($q$update members set name = 'Anna'$q$), 'two people cannot share a name';
  insert into members (group_id, name) values ((select id from ids where key = 'flat'), 'Emil');
  perform remove_member((select id from members where name = 'Emil'));
  assert (select count(*) from members) = 3, 'a person in no expenses is removed for good';
  assert pg_temp.refused(format('select remove_member(%L)', (select id from ids where key = 'anna'))),
    'the creator cannot be removed';

  -- Budgets.
  insert into budgets (group_id, category, ore) values ((select id from ids where key = 'flat'), 'Groceries', 300000);
  update budgets set ore = 350000;
  assert (select ore from budgets) = 350000, 'a member can set and change a budget';
  assert pg_temp.refused($q$update budgets set category = 'Dining'$q$), 'only a budget''s amount can be changed';
  assert pg_temp.refused(format($q$insert into budgets (group_id, category, ore) values (%L, 'Groceries', 1)$q$,
    (select id from ids where key = 'flat'))), 'one budget per category';
end $$;

-- Monthly payments: Ben adds rent that started on 31 January 2024. Every month since is recorded
-- exactly once, and a shorter month uses its last day.
insert into recurring (group_id, title, ore, category, day, next_due, paid_by, split, weights)
  select (select id from ids where key = 'flat'), 'Rent', 800000, 'Housing', 31, '2024-01-31',
         (select id from ids where key = 'anna'), array[(select id from ids where key = 'anna'), (select id from ids where key = 'ben')], array[3, 2];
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
  assert (select count(*) from expenses where title = 'Rent' and weights = array[3, 2]::bigint[]) = n, 'each recorded payment keeps the uneven split';
  update recurring set ore = 850000;
  assert (select ore from recurring) = 850000, 'a member can change a monthly payment';
end $$;

-- Ben replaces the link. Carl holds the old one: it is dead. The new one works.
insert into ids select 'new_code', new_invite_code((select id from ids where key = 'flat'));
select pg_temp.act_as('carl');
do $$ begin
  assert (select count(*) from recurring) = 0, 'outsider sees no monthly payments';
  assert (select count(*) from budgets) = 0, 'outsider sees no budgets';
  assert pg_temp.refused('update recurring set ore = 1'), 'outsider cannot change monthly payments';
  assert pg_temp.refused('update budgets set ore = 1'), 'outsider cannot change budgets';
  assert pg_temp.refused('delete from budgets'), 'outsider cannot remove budgets';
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
  assert pg_temp.refused(format('select remove_member(%L)', (select id from ids where key = 'ben'))),
    'only Ben or the creator can remove Ben';
  perform remove_member((select id from members where name = 'Carl'));
  assert (select count(*) from groups) = 0, 'Carl left and is outside again';
end $$;

-- Ben leaves. He is in recorded expenses, so his name stays for the balances; only his access goes.
select pg_temp.act_as('ben');
select remove_member((select id from ids where key = 'ben'));
do $$ begin
  assert (select count(*) from groups) = 0, 'Ben no longer sees the household';
end $$;
select pg_temp.act_as('anna');
do $$ begin
  assert (select count(*) from members where group_id = (select id from ids where key = 'flat')) = 3, 'Carl is gone, Ben''s name is kept';
  assert (select user_id is null from members where id = (select id from ids where key = 'ben')), 'Ben''s account is unlinked';
  assert pg_temp.refused(format('select remove_member(%L)', (select id from ids where key = 'ben'))),
    'a person without an account who is in recorded expenses cannot be removed';
end $$;

-- Jobs and logged work are private: Anna's are hers alone, also towards Ben, who shared a household with her.
insert into jobs (name, hourly_ore, period_day, timesheet) values ('Workshop', 15000, 21, true);
insert into ids select 'job', id from jobs;
insert into shifts (job_id, date, start_min, end_min, break_min) select id, '2026-12-18', 600, 900, 30 from jobs;
do $$ begin
  assert (select user_id from jobs) = auth.uid(), 'a job belongs to the account that made it';
  update jobs set hourly_ore = 16000, period_day = 1;
  update shifts set end_min = 930;
  assert (select hourly_ore from jobs) = 16000 and (select end_min from shifts) = 930, 'you can change your own job and work';
  assert pg_temp.refused('update jobs set period_day = 29'), 'a pay period starts on day 1 to 28';
  assert pg_temp.refused('update shifts set start_min = 1440'), 'a time of day is before midnight';
  assert pg_temp.refused($q$update jobs set user_id = '00000000-0000-0000-0000-00000000000b'$q$), 'a job cannot be handed to someone else';
end $$;
select pg_temp.act_as('ben');
do $$ begin
  assert (select count(*) from jobs) = 0 and (select count(*) from shifts) = 0, 'nobody else sees your jobs or work';
  assert pg_temp.refused('update jobs set hourly_ore = 1'), 'nobody else can change your job';
  assert pg_temp.refused('delete from jobs'), 'nobody else can delete your job';
  assert pg_temp.refused('update shifts set break_min = 0'), 'nobody else can change your work';
  assert pg_temp.refused('delete from shifts'), 'nobody else can delete your work';
  assert pg_temp.refused(format($q$insert into shifts (job_id, date, start_min, end_min) values (%L, '2026-12-18', 600, 900)$q$,
    (select id from ids where key = 'job'))), 'nobody else can log work on your job';
  assert pg_temp.refused($q$insert into jobs (user_id, name, hourly_ore) values ('00000000-0000-0000-0000-00000000000a', 'x', 1)$q$),
    'a job cannot be made in someone else''s name';
  insert into jobs (name, hourly_ore) values ('Café', 14000);
  insert into shifts (job_id, date, start_min, end_min) select id, '2026-12-18', 600, 900 from jobs;
  assert (select count(*) from jobs) = 1 and (select count(*) from shifts) = 1, 'Ben sees his own job and work only';
  assert pg_temp.refused(format('update shifts set job_id = %L', (select id from ids where key = 'job'))),
    'work cannot be moved onto someone else''s job';
end $$;

-- Signed out: nothing at all.
reset role;
set role anon;
select pg_temp.act_as('nobody');
do $$ begin
  assert pg_temp.refused('select * from groups'), 'signed-out visitors cannot read groups';
  assert pg_temp.refused('select * from expenses'), 'signed-out visitors cannot read expenses';
  assert pg_temp.refused('select * from jobs'), 'signed-out visitors cannot read jobs';
  assert pg_temp.refused('select * from shifts'), 'signed-out visitors cannot read logged work';
  assert pg_temp.refused($q$select create_group('x', 'household', 'x', '{}')$q$), 'signed-out visitors cannot create groups';
end $$;
reset role;

-- The creator deletes the group; its people and expenses go with it.
set role authenticated;
select pg_temp.act_as('anna');
delete from groups where id = (select id from ids where key = 'flat');
delete from jobs;
do $$ begin
  assert (select count(*) from groups) = 1, 'only the personal space is left';
end $$;
reset role;
do $$ begin
  assert (select count(*) from jobs) = 1 and (select count(*) from shifts) = 1, 'deleting a job removes its work, and only Anna''s own went';
  delete from auth.users where id = '00000000-0000-0000-0000-00000000000b';
  assert (select count(*) from jobs) = 0 and (select count(*) from shifts) = 0, 'removing an account removes its jobs and work';
end $$;
do $$ begin
  assert (select count(*) from expenses) = 0 and (select count(*) from members) = 1, 'deleting a group removes its people and expenses';
  assert (select count(*) from recurring) = 0, 'deleting a group removes its monthly payments';
  assert (select count(*) from budgets) = 0, 'deleting a group removes its budgets';
end $$;

select 'ALL ACCESS-RULE TESTS PASSED' as result;
