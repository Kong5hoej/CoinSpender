-- Jobs and the hours worked on them, for the Budget page. Run once, after
-- schema_3_editing_budgets_people.sql: Supabase Dashboard -> SQL Editor -> paste this file -> Run.
-- Until it is run, the Budget page says so and the rest of the app works as before.

-- A job paid by the hour. Private: only the account that made it can see it.
create table jobs (
  id uuid primary key default gen_random_uuid(),
  user_id uuid not null default auth.uid() references auth.users on delete cascade,
  name text not null check (length(trim(name)) between 1 and 60),
  hourly_ore bigint not null check (hourly_ore >= 0), -- pay for one hour, in øre
  -- The day of the month a pay period starts: 1 = calendar months, 21 = from the 21st to the 20th.
  period_day smallint not null default 1 check (period_day between 1 and 28),
  -- True when the employer wants the monthly timesheet in Excel. The three below go in its heading.
  timesheet boolean not null default false,
  sheet_name text not null default '' check (length(sheet_name) <= 80),
  sheet_number text not null default '' check (length(sheet_number) <= 40),
  sheet_dept text not null default '' check (length(sheet_dept) <= 40),
  created_at timestamptz not null default now()
);

-- One stretch of work on a job.
create table shifts (
  id uuid primary key default gen_random_uuid(),
  job_id uuid not null references jobs on delete cascade,
  date date not null,
  -- Minutes after midnight. An end at or before the start is on the next day (a night shift).
  start_min smallint not null check (start_min between 0 and 1439),
  end_min smallint not null check (end_min between 0 and 1439),
  break_min smallint not null default 0 check (break_min between 0 and 1439), -- unpaid
  created_at timestamptz not null default now()
);
create index shifts_by_job on shifts (job_id);

alter table jobs enable row level security;
alter table shifts enable row level security;
revoke all on jobs, shifts from anon, authenticated;
grant select, insert, delete, update (name, hourly_ore, period_day, timesheet, sheet_name, sheet_number, sheet_dept) on jobs to authenticated;
grant select, insert, delete, update (job_id, date, start_min, end_min, break_min) on shifts to authenticated;

create policy "your own jobs" on jobs for all to authenticated
  using (user_id = auth.uid()) with check (user_id = auth.uid());
create policy "work on your own jobs" on shifts for all to authenticated
  using (exists (select 1 from jobs where jobs.id = job_id and jobs.user_id = auth.uid()))
  with check (exists (select 1 from jobs where jobs.id = job_id and jobs.user_id = auth.uid()));
