create schema string_private;
revoke all on schema string_private from public, anon, authenticated;

create table string_private.profiles (
  id uuid primary key references auth.users(id) on delete cascade,
  handle text check (handle collate "C" ~ '^[A-Za-z][A-Za-z0-9_]{2,23}$'),
  handle_key text generated always as (lower(handle collate "C")) stored unique,
  handle_changed_at timestamptz,
  state text not null default 'active' check (state in ('active','hidden','deleting')),
  is_public boolean not null default false,
  discoverable boolean not null default false,
  consent text[] not null default '{}',
  generation bigint not null default 0,
  publisher text,
  avatar uuid,
  pending_avatar uuid,
  check (not discoverable or is_public),
  check (is_public or cardinality(consent)=0),
  check (avatar is distinct from pending_avatar or avatar is null)
);
create index string_discovery on string_private.profiles(handle_key,id)
  where is_public and discoverable and state='active';

create table string_private.shared_stats (
  owner uuid primary key references string_private.profiles on delete cascade,
  payload jsonb not null check (jsonb_typeof(payload)='object' and octet_length(payload::text)<=12288),
  published_at timestamptz not null default now()
);

create table string_private.mods (id uuid primary key references auth.users on delete cascade);
create table string_private.mod_queue (
  id bigint generated always as identity primary key,
  target uuid not null references string_private.profiles on delete cascade,
  reporter uuid references auth.users on delete set null,
  kind text not null check (kind in ('avatar','handle','profile','handle_review')),
  revision text not null,
  reason text not null,
  created_at timestamptz not null default now(),
  resolved_at timestamptz,
  unique nulls not distinct (target,reporter,kind,revision)
);
create index string_mod_pending on string_private.mod_queue(id) where resolved_at is null;
create index string_mod_target on string_private.mod_queue(target);
create index string_mod_reporter on string_private.mod_queue(reporter);

create table string_private.audit (
  id bigint generated always as identity primary key,
  moderator uuid references auth.users on delete set null,
  target uuid references string_private.profiles on delete set null,
  action text not null,
  at timestamptz not null default now()
);
create index string_audit_mod on string_private.audit(moderator);
create index string_audit_target on string_private.audit(target);

create table string_private.rate (
  owner uuid references auth.users on delete cascade,
  operation text,
  window_start timestamptz not null,
  hits integer not null,
  primary key(owner,operation)
);
create table string_private.name_rules (
  pattern text primary key,
  mode text not null check (mode in ('block','review'))
);
create table string_private.name_exceptions (
  id uuid references auth.users on delete cascade,
  handle_key text,
  primary key (id,handle_key)
);
-- The rule list is intentionally private. Expand it through reviewed migrations.
insert into string_private.name_rules values
  ('^(admin(istrator)?|moderator|stringsupport|stringstaff|staff|support|system|supabase|root)$','block'),
  ('(nigger|nigga|faggot|kike|wetback|raghead|gook|tranny|whitepower|heilhitler|siegheil|neonazi)','block'),
  ('^(1488|14words|bloodandsoil|[a-z]*(1488|14words)[a-z]*)$','review');

alter table string_private.profiles enable row level security;
alter table string_private.shared_stats enable row level security;
alter table string_private.mods enable row level security;
alter table string_private.mod_queue enable row level security;
alter table string_private.audit enable row level security;
alter table string_private.rate enable row level security;
alter table string_private.name_rules enable row level security;
alter table string_private.name_exceptions enable row level security;

insert into storage.buckets(id,name,public,file_size_limit,allowed_mime_types)
values ('string-avatars','string-avatars',false,65536,array['image/jpeg']);

-- Restrictive policies protect this bucket even if another project feature adds
-- a permissive policy to storage.objects. Service-verified media uses the API.
create policy string_avatar_gateway on storage.objects as restrictive
  for all to anon,authenticated
  using (bucket_id <> 'string-avatars') with check (bucket_id <> 'string-avatars');

do $$
begin
  if to_regprocedure('public.rls_auto_enable()') is not null then
    revoke execute on function public.rls_auto_enable() from public, anon, authenticated;
  end if;
end $$;

create function string_private.charge(actor uuid, op text, seconds integer, allowed integer)
returns void language plpgsql set search_path='' as $$
declare used integer;
begin
  insert into string_private.rate as r values (actor,op,statement_timestamp(),1)
  on conflict(owner,operation) do update set
    hits=case when r.window_start<=statement_timestamp()-make_interval(secs=>seconds) then 1 else r.hits+1 end,
    window_start=case when r.window_start<=statement_timestamp()-make_interval(secs=>seconds)
      then statement_timestamp() else r.window_start end
  returning hits into used;
  if used>allowed then raise sqlstate 'PT429' using message='Try again later.'; end if;
end $$;

create function string_private.valid_actor(actor uuid) returns boolean
language sql stable set search_path='' as $$
  select actor is not null and exists (
    select 1 from auth.users where id=actor and email_confirmed_at is not null
    and deleted_at is null and (banned_until is null or banned_until<now())
  );
$$;

create function string_private.moderation(candidate text) returns text
language sql stable set search_path='' as $$
  with normal as (
    select lower(candidate collate "C") as plain,
      regexp_replace(translate(lower(candidate collate "C"),'013457','oieast'),'_','','g') as folded
  )
  select coalesce((select mode from string_private.name_rules,normal
    where plain ~ pattern or folded ~ pattern
      or regexp_replace(folded,'(.)\1{2,}','\1\1','g') ~ pattern
    order by mode limit 1),'allow');
$$;

create function string_private.keys() returns text[] language sql immutable set search_path='' as $$
 select array['total','songs','artists','albums','periods','library'];
$$;

create function string_private.safe_summary(value jsonb) returns boolean
language plpgsql immutable set search_path='' as $$
declare k text; v jsonb; item jsonb; field jsonb;
begin
  if value is null or jsonb_typeof(value)<>'object' or octet_length(value::text)>12288 then return false; end if;
  for k,v in select * from jsonb_each(value) loop
    if k=any(array['songs','artists','albums']) then
      if jsonb_typeof(v)<>'array' or jsonb_array_length(v)>5 then return false; end if;
      for item in select * from jsonb_array_elements(v) loop
        if jsonb_typeof(item)<>'array' or jsonb_array_length(item)<>(case when k='artists' then 1 else 2 end) then
          return false;
        end if;
        for field in select * from jsonb_array_elements(item) loop
          if jsonb_typeof(field)<>'string' or char_length(field#>>'{}') not between 1 and 100
            or (field#>>'{}') ~ '[[:cntrl:]]|[/\\]' then return false; end if;
        end loop;
      end loop;
    elsif k='total' then
      if jsonb_typeof(v)<>'number' or v::text !~ '^[0-9]{1,10}$' then return false; end if;
    elsif k in ('periods','library') then
      if jsonb_typeof(v)<>'array' or jsonb_array_length(v)<>3 then return false; end if;
      for field in select * from jsonb_array_elements(v) loop
        if jsonb_typeof(field)<>'number' or field::text !~ '^[0-9]{1,10}$' then return false; end if;
      end loop;
    else return false;
    end if;
  end loop;
  return true;
end $$;

-- The exposed dispatcher grants only these explicitly checked operations.
create function public.string_profile(op text, args jsonb default '{}') returns jsonb
language plpgsql security definer set search_path='' as $$
declare
  actor uuid := auth.uid();
  p string_private.profiles;
  entry string_private.mod_queue;
  owner_view boolean;
  wanted text;
  selection text[];
  value jsonb;
  output jsonb;
  decision text;
  enabled boolean;
  mod_ok boolean;
begin
  if not string_private.valid_actor(actor) then raise sqlstate 'PT403' using message='Verify your email first.'; end if;
  if jsonb_typeof(args)<>'object' or octet_length(args::text)>14336 then
    raise sqlstate 'PT400' using message='Invalid profile request.';
  end if;
  if op='self' then
    insert into string_private.profiles(id) values(actor) on conflict do nothing;
  end if;
  select pr.* into p from string_private.profiles pr where pr.id=actor;
  if p.id is null or p.state='deleting' then raise sqlstate 'PT403' using message='Profile unavailable.'; end if;
  owner_view := op='self';
  if op='find' then
    perform string_private.charge(actor,'read',60,30);
    select pr.* into p from string_private.profiles pr
      where handle_key=lower(args->>'handle' collate "C") and is_public and state='active' and length(args->>'handle')<=24;
  elsif op='directory' then
    perform string_private.charge(actor,'read',60,30);
    select coalesce(jsonb_agg(q.handle order by q.handle_key),'[]') into output
    from (select pr.handle,pr.handle_key from string_private.profiles pr
      where pr.state='active' and pr.is_public and pr.discoverable
        and pr.handle_key>left(coalesce(args->>'after',''),24)
      order by pr.handle_key limit 20) q;
    return output;
  elsif op='report' then
    perform string_private.charge(actor,'report',86400,5);
    select pr.* into p from string_private.profiles pr where handle_key=lower(args->>'handle' collate "C")
      and is_public and state='active' and id<>actor;
    if p.id is null or coalesce(args->>'kind','') not in ('avatar','handle','profile')
      or coalesce(args->>'reason','') not in ('hate','sexual','violence','impersonation','other') then
      raise sqlstate 'PT400' using message='Report unavailable.';
    end if;
    if args->>'kind'='avatar' and (p.avatar is null or p.avatar::text is distinct from args->>'avatar') then
      raise sqlstate 'PT409' using message='Refresh the profile before reporting this picture.';
    end if;
    insert into string_private.mod_queue(target,reporter,kind,revision,reason)
    values(p.id,actor,args->>'kind',case when args->>'kind'='avatar' then p.avatar::text else p.handle_key end,args->>'reason')
    on conflict do nothing;
    return '{}'::jsonb;
  elsif op in ('mod_queue','moderate') then
    mod_ok := (auth.jwt()->>'aal'='aal2') and exists(select 1 from string_private.mods where id=actor)
      and exists(select 1 from auth.sessions where id::text=auth.jwt()->>'session_id' and user_id=actor);
    if not coalesce(mod_ok,false) then raise sqlstate 'PT403' using message='Moderator sign-in required.'; end if;
    if op='mod_queue' then
      select coalesce(jsonb_agg(q order by q.id),'[]') into output from (
        select m.id,m.kind,m.target,m.revision,m.reason,pr.handle
        from string_private.mod_queue m join string_private.profiles pr on pr.id=m.target
        where m.resolved_at is null and m.id>coalesce((args->>'after')::bigint,0)
        order by m.id limit 20
      ) q;
      return output;
    end if;
    decision := args->>'decision';
    select * into entry from string_private.mod_queue where id=(args->>'id')::bigint
      and (resolved_at is null or decision='restore') for update;
    if not found then raise sqlstate 'PT409' using message='Review already closed.'; end if;
    select pr.* into p from string_private.profiles pr where pr.id=entry.target for update;
    case decision
      when 'approve_picture' then
        if p.pending_avatar::text is distinct from entry.revision then raise sqlstate 'PT409'; end if;
        update string_private.profiles set avatar=p.pending_avatar,pending_avatar=null where id=p.id;
      when 'remove_picture' then
        update string_private.profiles set
          avatar=case when avatar::text=entry.revision then null else avatar end,
          pending_avatar=case when pending_avatar::text=entry.revision then null else pending_avatar end where id=p.id;
      when 'allow_handle' then
        if entry.kind<>'handle_review' then raise sqlstate 'PT400'; end if;
        insert into string_private.name_exceptions values(p.id,lower(entry.revision collate "C")) on conflict do nothing;
      when 'require_rename' then
        if p.handle_key is distinct from entry.revision then raise sqlstate 'PT409'; end if;
        update string_private.profiles set handle=null,handle_changed_at=null,is_public=false,discoverable=false,
          consent='{}',generation=generation+1,publisher=null where id=p.id;
        delete from string_private.shared_stats where owner=p.id;
      when 'hide' then
        update string_private.profiles set state='hidden',is_public=false,discoverable=false,
          generation=generation+1,publisher=null,consent='{}' where id=p.id and state<>'deleting';
        delete from string_private.shared_stats where owner=p.id;
      when 'restore' then
        update string_private.profiles set state='active' where id=p.id and state='hidden';
      when 'dismiss' then null;
      else raise sqlstate 'PT400';
    end case;
    update string_private.mod_queue set resolved_at=now() where id=entry.id;
    insert into string_private.audit(moderator,target,action) values(actor,p.id,decision);
    return '{}'::jsonb;
  elsif op<>'self' then
    owner_view := true;
    select pr.* into p from string_private.profiles pr where pr.id=actor for update;
    if p.state='deleting' then raise sqlstate 'PT403'; end if;
    if op='handle' then
      if p.state<>'active' then raise sqlstate 'PT403'; end if;
      perform string_private.charge(actor,'handle',3600,6);
      wanted := args->>'handle';
      if wanted is null or wanted collate "C" !~ '^[A-Za-z][A-Za-z0-9_]{2,23}$' then
        return jsonb_build_object('error','Use 3–24 letters, numbers or underscores, starting with a letter.');
      end if;
      if p.handle is not null and p.handle_changed_at>now()-interval '7 days' and p.handle is distinct from wanted then
        return jsonb_build_object('error','You can change your username once per week.');
      end if;
      decision := string_private.moderation(wanted);
      if decision='block' then return jsonb_build_object('error','Choose another username.'); end if;
      if decision='review' and not exists(select 1 from string_private.name_exceptions where id=actor and handle_key=lower(wanted collate "C")) then
        insert into string_private.mod_queue(target,kind,revision,reason)
        values(actor,'handle_review',wanted,'username rules') on conflict do nothing;
        return jsonb_build_object('error','Username sent for review. You can choose another.');
      end if;
      begin
        update string_private.profiles set handle_changed_at=case when p.handle is distinct from wanted then now() else p.handle_changed_at end,
          handle=wanted where id=actor;
      exception when unique_violation then
        return jsonb_build_object('error','That username is unavailable.');
      end;
    elsif op='visibility' then
      enabled := args->'public'='true'::jsonb;
      if enabled and (p.handle is null or p.state<>'active') then raise sqlstate 'PT409' using message='Choose an approved username first.'; end if;
      if enabled is true then
        update string_private.profiles set is_public=true,discoverable=args->'discoverable' is not distinct from 'true'::jsonb where id=actor;
      else
        update string_private.profiles set is_public=false,discoverable=false,consent='{}',publisher=null,generation=generation+1 where id=actor;
        delete from string_private.shared_stats where owner=actor;
      end if;
    elsif op in ('consent','revoke') then
      if jsonb_typeof(args->'fields') is distinct from 'array' or jsonb_array_length(args->'fields')>6 then raise sqlstate 'PT400'; end if;
      select coalesce(array_agg(distinct key order by key),'{}') into selection from jsonb_array_elements_text(args->'fields') key;
      if op='revoke' then
        select coalesce(array_agg(key order by key),'{}') into selection
          from unnest(p.consent) key where not key=any(selection);
      end if;
      if not selection<@string_private.keys()
        or (cardinality(selection)>0 and (not p.is_public or p.state<>'active')) then raise sqlstate 'PT400'; end if;
      update string_private.profiles set consent=selection,generation=generation+1,
        publisher=case when cardinality(selection)=0 then null else publisher end where id=actor;
      if cardinality(selection)=0 then delete from string_private.shared_stats where owner=actor;
      else
        update string_private.shared_stats set payload=coalesce(
          (select jsonb_object_agg(key, val) from jsonb_each(payload) as f(key,val) where key=any(selection)),'{}')
        where owner=actor;
      end if;
    elsif op='publisher' then
      if not p.is_public or cardinality(p.consent)=0 or coalesce(args->>'device','') !~ '^[a-f0-9]{32}$'
        or (p.publisher is not null and p.publisher<>args->>'device' and args->'replace' is distinct from 'true'::jsonb) then
        raise sqlstate 'PT409' using message='Confirm the publishing device.';
      end if;
      update string_private.profiles set publisher=args->>'device',generation=generation+1 where id=actor;
    elsif op='sync' then
      value:=args->'summary';
      if not p.is_public or p.state<>'active' or cardinality(p.consent)=0 or p.publisher is null
        or p.publisher is distinct from args->>'device' or to_jsonb(p.generation) is distinct from args->'generation' then
        raise sqlstate 'PT409' using message='Refresh publishing permissions.';
      end if;
      if not string_private.safe_summary(value)
        or exists(select 1 from jsonb_object_keys(value) as k where not k=any(p.consent)) then
        raise sqlstate 'PT400' using message='Invalid public summary.';
      end if;
      if not exists(select 1 from string_private.shared_stats where owner=actor and payload=value) then
        perform string_private.charge(actor,'stats',86400,1);
        insert into string_private.shared_stats(owner,payload) values(actor,value)
          on conflict(owner) do update set payload=excluded.payload,published_at=now();
      end if;
    else raise sqlstate 'PT400' using message='Unknown profile request.';
    end if;
    select pr.* into p from string_private.profiles pr where pr.id=actor;
  end if;
  if p.id is null then raise sqlstate 'PT404' using message='Profile unavailable.'; end if;
  select payload into value from string_private.shared_stats where owner=p.id;
  output := jsonb_build_object('id',p.id,'handle',p.handle,'avatar',p.avatar,'summary',coalesce(value,'{}'));
  if owner_view then
    output := output || jsonb_build_object('public',p.is_public,'discoverable',p.discoverable,'fields',p.consent,
      'generation',p.generation,'publisher',p.publisher,'pending_avatar',p.pending_avatar,'state',p.state,
      'published_at',(select extract(epoch from published_at)::bigint from string_private.shared_stats where owner=p.id),
      'moderator',exists(select 1 from string_private.mods where id=actor));
  end if;
  return output;
end $$;
revoke execute on function public.string_profile(text,jsonb) from public,anon;
grant execute on function public.string_profile(text,jsonb) to authenticated;

create function public.string_media(actor uuid, op text, args jsonb default '{}') returns jsonb
language plpgsql security definer set search_path='' as $$
declare p string_private.profiles; subject_id uuid; revision uuid; removed uuid[];
begin
  if not string_private.valid_actor(actor) then raise sqlstate 'PT403'; end if;
  if op='image' then
    if not exists (select 1 from string_private.profiles where id=actor and state<>'deleting') then raise sqlstate 'PT403'; end if;
    perform string_private.charge(actor,'image',60,30);
    subject_id := (args->>'owner')::uuid;
    revision := (args->>'revision')::uuid;
    select pr.* into p from string_private.profiles pr where id=subject_id;
    if p.id is null or p.state='deleting' or revision is null or not (
      (p.state='active' and p.is_public and revision=p.avatar)
      or (actor=p.id and revision in (p.avatar,p.pending_avatar))
      or (revision in (p.avatar,p.pending_avatar)
          and exists(select 1 from string_private.mods where id=actor)
          and exists(select 1 from auth.sessions where id::text=args->>'session' and user_id=actor))
    ) is true then raise sqlstate 'PT404'; end if;
    return to_jsonb(p.id::text || '/' || revision::text || '.jpg');
  end if;
  select pr.* into p from string_private.profiles pr where id=actor for update;
  if p.id is null then raise sqlstate 'PT403'; end if;
  if op='delete' then
    update string_private.profiles set state='deleting',is_public=false,discoverable=false,consent='{}',
      publisher=null,generation=generation+1 where id=actor;
    delete from string_private.shared_stats where owner=actor;
    return '{}'::jsonb;
  end if;
  if op='delete_attempt' then
    perform string_private.charge(actor,'delete',3600,5);
    return '{}'::jsonb;
  end if;
  if op='orphan' then
    revision := (args->>'revision')::uuid;
    return to_jsonb(revision is not null and revision is distinct from p.avatar and revision is distinct from p.pending_avatar);
  end if;
  if p.state<>'active' and not (p.state='hidden' and op='remove_avatar') then raise sqlstate 'PT403'; end if;
  if op='reserve_avatar' then
    perform string_private.charge(actor,'avatar',86400,2);
    return '{}'::jsonb;
  elsif op='avatar' then
    revision := (args->>'revision')::uuid;
    if revision is null then raise sqlstate 'PT400'; end if;
    removed:=array_remove(array[p.pending_avatar],null);
    update string_private.profiles set pending_avatar=revision where id=actor;
    update string_private.mod_queue set resolved_at=now() where target=actor and kind='avatar' and reporter is null and resolved_at is null;
    insert into string_private.mod_queue(target,kind,revision,reason) values(actor,'avatar',revision::text,'new picture');
  elsif op='remove_avatar' then
    removed:=array_remove(array[p.avatar,p.pending_avatar],null);
    update string_private.profiles set avatar=null,pending_avatar=null where id=actor;
    update string_private.mod_queue set resolved_at=now() where target=actor and kind='avatar' and resolved_at is null;
  else raise sqlstate 'PT400';
  end if;
  return to_jsonb(removed);
end $$;
revoke execute on function public.string_media(uuid,text,jsonb) from public,anon,authenticated;
grant execute on function public.string_media(uuid,text,jsonb) to service_role;

revoke all on all tables in schema string_private from public,anon,authenticated;
revoke execute on all functions in schema string_private from public,anon,authenticated;
