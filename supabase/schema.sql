-- CoinSpender database. Run once: Supabase Dashboard -> SQL Editor -> paste this file -> Run.
-- The access rules below are tested by supabase/tests (see README).

create table groups (
  id uuid primary key default gen_random_uuid(),
  name text not null check (length(trim(name)) between 1 and 80),
  kind text not null check (kind in ('personal', 'household', 'occasion')),
  -- Whoever knows this code can join the group. Replaceable through new_invite_code().
  invite_code uuid not null unique default gen_random_uuid(),
  created_by uuid not null references auth.users,
  created_at timestamptz not null default now()
);
create unique index one_personal_space_each on groups (created_by) where kind = 'personal';

-- A person in a group. user_id is empty until that person joins with their own account,
-- so you can split costs with people who have not signed up (yet).
create table members (
  id uuid primary key default gen_random_uuid(),
  seq bigint generated always as identity, -- display order
  group_id uuid not null references groups on delete cascade,
  name text not null check (length(trim(name)) between 1 and 40),
  user_id uuid references auth.users on delete set null,
  unique (group_id, name),
  unique (group_id, user_id)
);

create table expenses (
  id uuid primary key default gen_random_uuid(),
  group_id uuid not null references groups on delete cascade,
  title text not null check (length(trim(title)) between 1 and 120),
  ore bigint not null check (ore > 0), -- amount in øre
  category text not null,
  date date not null,
  paid_by uuid not null references members,
  split uuid[] not null check (cardinality(split) > 0), -- member ids sharing the cost equally
  settlement boolean not null default false,
  created_at timestamptz not null default now()
);

-- Access. Nothing is reachable without signing in, and then only through the policies below.
alter table groups enable row level security;
alter table members enable row level security;
alter table expenses enable row level security;
revoke all on groups, members, expenses from anon, authenticated;
grant select, delete on groups to authenticated;
grant select, insert on members to authenticated;
grant select, insert, delete on expenses to authenticated;

-- "security definer" lets this read members without re-entering the members policy (endless recursion).
create function is_member(gid uuid) returns boolean
language sql stable security definer set search_path = public as $$
  select exists (select 1 from members where group_id = gid and user_id = auth.uid());
$$;

create policy "see your groups" on groups for select to authenticated using (is_member(id));
create policy "only the creator deletes a group" on groups for delete to authenticated using (created_by = auth.uid());

create policy "see people in your groups" on members for select to authenticated using (is_member(group_id));
-- Members can add people without an account. Tying a person to an account only happens in join_group().
create policy "add people to your groups" on members for insert to authenticated
  with check (is_member(group_id) and user_id is null);

create policy "see expenses in your groups" on expenses for select to authenticated using (is_member(group_id));
create policy "add expenses to your groups" on expenses for insert to authenticated with check (is_member(group_id));
create policy "delete expenses in your groups" on expenses for delete to authenticated using (is_member(group_id));

-- Creates a group with the caller as its first member, plus any people named in `others`.
create function create_group(group_name text, group_kind text, my_name text, others text[]) returns uuid
language plpgsql security definer set search_path = public as $$
declare gid uuid;
begin
  if auth.uid() is null then raise exception 'Not signed in'; end if;
  insert into groups (name, kind, created_by) values (trim(group_name), group_kind, auth.uid()) returning id into gid;
  insert into members (group_id, name, user_id) values (gid, trim(my_name), auth.uid());
  insert into members (group_id, name)
    select gid, trim(n) from unnest(others) with ordinality as o(n, ord) where trim(n) <> '' order by ord;
  return gid;
end $$;

-- What an invite link leads to: the group's name and the people nobody has claimed yet.
-- Returns null for an unknown or replaced code.
create function invite_info(code uuid) returns json
language sql stable security definer set search_path = public as $$
  select json_build_object(
    'group_id', g.id,
    'group_name', g.name,
    'joined', is_member(g.id),
    'open_names', coalesce((
      select json_agg(json_build_object('id', m.id, 'name', m.name) order by m.seq)
      from members m where m.group_id = g.id and m.user_id is null), '[]'::json))
  from groups g
  where g.invite_code = code and g.kind <> 'personal' and auth.uid() is not null;
$$;

-- Joins the caller to the group behind an invite code: as an existing unclaimed person
-- (member_id) or, when member_id is null, as a new person called new_name.
create function join_group(code uuid, member_id uuid, new_name text) returns uuid
language plpgsql security definer set search_path = public as $$
declare gid uuid;
begin
  if auth.uid() is null then raise exception 'Not signed in'; end if;
  select id into gid from groups where invite_code = code and kind <> 'personal';
  if gid is null then raise exception 'This invite link is no longer valid.'; end if;
  if is_member(gid) then return gid; end if;
  if member_id is not null then
    update members set user_id = auth.uid() where id = member_id and group_id = gid and user_id is null;
    if not found then raise exception 'Someone else just took that name. Pick another.'; end if;
  else
    begin
      insert into members (group_id, name, user_id) values (gid, trim(new_name), auth.uid());
    exception when unique_violation then
      raise exception 'Someone in this group is already called %. Pick that name from the list instead.', trim(new_name);
    end;
  end if;
  return gid;
end $$;

-- Makes the old invite link stop working.
create function new_invite_code(gid uuid) returns uuid
language plpgsql security definer set search_path = public as $$
declare code uuid := gen_random_uuid();
begin
  if not is_member(gid) then raise exception 'You are not in this group.'; end if;
  update groups set invite_code = code where id = gid;
  return code;
end $$;

revoke execute on function is_member, create_group, invite_info, join_group, new_invite_code from public, anon;
grant execute on function is_member, create_group, invite_info, join_group, new_invite_code to authenticated;
