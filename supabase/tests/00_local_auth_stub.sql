-- Stands in for the parts of Supabase the schema relies on, so the access rules can be
-- tested on a throwaway plain Postgres. Never run this against a real Supabase project.
create role anon;
create role authenticated;
create schema auth;
create table auth.users (id uuid primary key);
create function auth.uid() returns uuid language sql stable as $$
  select nullif(current_setting('request.jwt.claim.sub', true), '')::uuid;
$$;
grant usage on schema auth to anon, authenticated;
grant usage on schema public to anon, authenticated;
