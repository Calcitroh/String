-- The hosted pilot admits only explicitly enrolled Auth IDs. The flag stays
-- closed until a separate release decision. Auth signup has its own dashboard
-- setting and must also stay disabled during the pilot.
create table string_private.pilot_settings (
  singleton boolean primary key default true check (singleton),
  open_to_verified_users boolean not null default false
);
insert into string_private.pilot_settings default values;

create table string_private.pilot_members (
  id uuid primary key references auth.users(id) on delete cascade
);

alter table string_private.pilot_members enable row level security;
alter table string_private.pilot_settings enable row level security;
revoke all on string_private.pilot_members, string_private.pilot_settings from public, anon, authenticated;

create or replace function string_private.valid_actor(actor uuid) returns boolean
language sql stable set search_path='' as $$
  select actor is not null and exists (
    select 1 from auth.users
    where id=actor and email_confirmed_at is not null
      and deleted_at is null and (banned_until is null or banned_until<now())
  ) and (
    exists (select 1 from string_private.pilot_settings where open_to_verified_users)
    or exists (select 1 from string_private.pilot_members where id=actor)
  );
$$;
