-- Monthly payments (rent, subscriptions). Run once, after schema.sql:
-- Supabase Dashboard -> SQL Editor -> paste this file -> Run.

-- A payment that comes every month. post_recurring() records each one as an expense when it falls due.
create table recurring (
  id uuid primary key default gen_random_uuid(),
  group_id uuid not null references groups on delete cascade,
  title text not null check (length(trim(title)) between 1 and 120),
  ore bigint not null check (ore > 0), -- amount in øre
  category text not null,
  day smallint not null check (day between 1 and 31), -- day of the month; a shorter month uses its last day
  next_due date not null, -- the next payment that is not recorded as an expense yet
  paid_by uuid not null references members,
  split uuid[] not null check (cardinality(split) > 0),
  created_at timestamptz not null default now()
);

alter table recurring enable row level security;
revoke all on recurring from anon, authenticated;
grant select, insert, delete on recurring to authenticated;
create policy "see monthly payments in your groups" on recurring for select to authenticated using (is_member(group_id));
create policy "add monthly payments to your groups" on recurring for insert to authenticated with check (is_member(group_id));
create policy "stop monthly payments in your groups" on recurring for delete to authenticated using (is_member(group_id));

-- Records every payment that has fallen due in the caller's groups. The app calls it each time it loads.
-- "for update" locks the row, so two people opening the app at the same moment cannot record a payment twice.
create function post_recurring() returns void
language plpgsql security definer set search_path = public as $$
declare r recurring; month_start date;
begin
  for r in select * from recurring where is_member(group_id) and next_due <= current_date for update loop
    while r.next_due <= current_date loop
      insert into expenses (group_id, title, ore, category, date, paid_by, split)
        values (r.group_id, r.title, r.ore, r.category, r.next_due, r.paid_by, r.split);
      month_start := date_trunc('month', r.next_due) + interval '1 month';
      r.next_due := least(month_start + (r.day - 1), (month_start + interval '1 month' - interval '1 day')::date);
    end loop;
    update recurring set next_due = r.next_due where id = r.id;
  end loop;
end $$;

revoke execute on function post_recurring from public, anon;
grant execute on function post_recurring to authenticated;
