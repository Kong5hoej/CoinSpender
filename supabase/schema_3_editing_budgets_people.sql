-- Editing, uneven splits, budgets, and renaming or removing people. Run once, after
-- schema_2_monthly_payments.sql: Supabase Dashboard -> SQL Editor -> paste this file -> Run.
-- Run it BEFORE publishing the app version that uses it; the older app keeps working with it in place.

-- Uneven splits: one weight per person in "split", in the same order. Empty = equal shares.
-- A weight is either a share (2 and 1) or an exact amount in øre; both ways a person carries
-- ore * weight / sum of weights.
alter table expenses add column weights bigint[] not null default '{}',
  add constraint expenses_weights_fit check (
    cardinality(weights) = 0 or (cardinality(weights) = cardinality(split) and 0 <= all(weights) and 0 < any(weights)));
alter table recurring add column weights bigint[] not null default '{}',
  add constraint recurring_weights_fit check (
    cardinality(weights) = 0 or (cardinality(weights) = cardinality(split) and 0 <= all(weights) and 0 < any(weights)));

-- Editing. Only the listed columns: an entry cannot be moved to another group or turned into a repayment.
grant update (title, ore, category, date, paid_by, split, weights) on expenses to authenticated;
create policy "edit expenses in your groups" on expenses for update to authenticated
  using (is_member(group_id)) with check (is_member(group_id));
grant update (title, ore, category, day, next_due, paid_by, split, weights) on recurring to authenticated;
create policy "edit monthly payments in your groups" on recurring for update to authenticated
  using (is_member(group_id)) with check (is_member(group_id));

-- The same function as before, now carrying the weights over to each recorded expense.
create or replace function post_recurring() returns void
language plpgsql security definer set search_path = public as $$
declare r recurring; month_start date;
begin
  for r in select * from recurring where is_member(group_id) and next_due <= current_date for update loop
    while r.next_due <= current_date loop
      insert into expenses (group_id, title, ore, category, date, paid_by, split, weights)
        values (r.group_id, r.title, r.ore, r.category, r.next_due, r.paid_by, r.split, r.weights);
      month_start := date_trunc('month', r.next_due) + interval '1 month';
      r.next_due := least(month_start + (r.day - 1), (month_start + interval '1 month' - interval '1 day')::date);
    end loop;
    update recurring set next_due = r.next_due where id = r.id;
  end loop;
end $$;

-- People: a name can be changed and a MobilePay number added. Not user_id: that stays with join_group.
alter table members add column phone text check (phone ~ '^\+?[0-9]{8,15}$');
grant update (name, phone) on members to authenticated;
create policy "rename people in your groups" on members for update to authenticated
  using (is_member(group_id)) with check (is_member(group_id));

-- Removes a person from a group, or lets you leave one. Someone who appears in recorded expenses
-- keeps their name there (the balances need it) and only loses access; anyone else is deleted.
create function remove_member(mid uuid) returns void
language plpgsql security definer set search_path = public as $$
declare m members; g groups; used boolean;
begin
  select * into m from members where id = mid;
  if m.id is null or not is_member(m.group_id) then raise exception 'You are not in this group.'; end if;
  select * into g from groups where id = m.group_id;
  if m.user_id = g.created_by then
    raise exception 'The person who created the group cannot leave it. Delete the group instead.';
  end if;
  if m.user_id is not null and m.user_id <> auth.uid() and g.created_by <> auth.uid() then
    raise exception 'Only % or the person who created the group can do that.', m.name;
  end if;
  used := exists (select 1 from expenses where paid_by = mid or mid = any(split))
       or exists (select 1 from recurring where paid_by = mid or mid = any(split));
  if not used then
    delete from members where id = mid;
  elsif m.user_id is not null then
    update members set user_id = null where id = mid;
  else
    raise exception '% is part of recorded expenses. Change or delete those first.', m.name;
  end if;
end $$;

revoke execute on function remove_member from public, anon;
grant execute on function remove_member to authenticated;

-- A spending limit for one category in one group: per month, or for the whole of an occasion.
create table budgets (
  id uuid primary key default gen_random_uuid(),
  group_id uuid not null references groups on delete cascade,
  category text not null,
  ore bigint not null check (ore > 0), -- amount in øre
  unique (group_id, category)
);

alter table budgets enable row level security;
revoke all on budgets from anon, authenticated;
grant select, insert, delete, update (ore) on budgets to authenticated;
create policy "see budgets in your groups" on budgets for select to authenticated using (is_member(group_id));
create policy "set budgets in your groups" on budgets for insert to authenticated with check (is_member(group_id));
create policy "change budgets in your groups" on budgets for update to authenticated
  using (is_member(group_id)) with check (is_member(group_id));
create policy "remove budgets in your groups" on budgets for delete to authenticated using (is_member(group_id));
