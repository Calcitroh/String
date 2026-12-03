-- An anonymized human report must coexist with automatic picture reviews and
-- with reports by other former users. Only open work needs deduplication.
alter table string_private.mod_queue
  drop constraint mod_queue_target_reporter_kind_revision_key;
create unique index string_open_user_report on string_private.mod_queue(target,reporter,kind,revision)
  where reporter is not null and resolved_at is null;
create unique index string_open_system_review on string_private.mod_queue(target,kind,revision)
  where reason in ('new picture','username rules') and resolved_at is null;

alter table string_private.profiles add column hide_case bigint references string_private.mod_queue on delete set null;
create unique index string_active_hide_case on string_private.profiles(hide_case) where hide_case is not null;
-- Reuse an identifiable historic case. Older installations can have a hidden
-- profile even after the original report and audit rows have been pruned.
update string_private.profiles p set hide_case = (
  select q.id from string_private.mod_queue q join string_private.audit a
    on a.target=q.target and a.at=q.resolved_at and a.action='hide'
  where q.target=p.id order by a.at desc,q.id desc limit 1
) where p.state='hidden';
with recovered as (
  insert into string_private.mod_queue(target,kind,revision,reason,resolved_at)
    select id,'profile',id::text,'existing profile suspension',now()
    from string_private.profiles where state='hidden' and hide_case is null
  returning id,target
) update string_private.profiles p set hide_case=r.id from recovered r where p.id=r.target;

-- Older clients could dismiss a pending picture without finishing the review.
update string_private.profiles p set pending_avatar=null where pending_avatar is not null and not exists (
  select 1 from string_private.mod_queue q where q.target=p.id and q.reason='new picture'
    and q.revision=p.pending_avatar::text and q.resolved_at is null
);

create function string_private.verified_user(actor uuid) returns boolean language sql stable set search_path='' as $$
  select exists (select 1 from auth.users where id=actor and email_confirmed_at is not null
    and deleted_at is null and (banned_until is null or banned_until<now()));
$$;
create function string_private.assured(actor uuid, aal text) returns boolean language sql stable set search_path='' as $$
  select coalesce(aal='aal2',false) or not exists (
    select 1 from auth.mfa_factors f where f.user_id=actor and f.status='verified'
  );
$$;
revoke all on function string_private.verified_user(uuid),string_private.assured(uuid,text) from public,anon,authenticated;

create function string_private.withdraw_pilot_member() returns trigger language plpgsql security definer set search_path='' as $$
begin
  if not exists (select 1 from string_private.pilot_settings where open_to_verified_users) then
    update string_private.profiles set is_public=false,discoverable=false,consent='{}',
      publisher=null,generation=generation+1 where id=old.id;
    delete from string_private.shared_stats where owner=old.id;
  end if;
  return old;
end $$;
revoke all on function string_private.withdraw_pilot_member() from public,anon,authenticated;
create trigger string_withdraw_pilot after delete on string_private.pilot_members
  for each row execute function string_private.withdraw_pilot_member();
-- Existing installations can already contain withdrawn pilot accounts.
with withdrawn as (
  update string_private.profiles p set is_public=false,discoverable=false,consent='{}',
    publisher=null,generation=generation+1 where not exists (
      select 1 from string_private.pilot_settings where open_to_verified_users
    ) and not exists (select 1 from string_private.pilot_members where id=p.id)
  returning p.id
) delete from string_private.shared_stats s using withdrawn w where s.owner=w.id;

create or replace function public.string_profile(op text, args jsonb default '{}') returns jsonb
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
  if not string_private.verified_user(actor) or not string_private.assured(actor,auth.jwt()->>'aal') then
    raise sqlstate 'PT403' using message='Verified sign-in required.';
  end if;
  if op is null or jsonb_typeof(args) is distinct from 'object' or octet_length(args::text)>14336 then
    raise sqlstate 'PT400' using message='Invalid profile request.';
  end if;
  if not string_private.valid_actor(actor) then
    if op='self' then
      select pr.* into p from string_private.profiles pr where pr.id=actor;
      if found then return jsonb_build_object('id',actor,'generation',p.generation,
        'state',case when p.state='deleting' then 'deleting' else 'restricted' end); end if;
    end if;
    raise sqlstate 'PT403' using message='Profile access unavailable.';
  end if;
  if op='self' then
    insert into string_private.profiles(id) values(actor) on conflict do nothing;
  end if;
  select pr.* into p from string_private.profiles pr where pr.id=actor;
  if op='self' and p.state='deleting' then
    return jsonb_build_object('id',actor,'state','deleting','generation',p.generation);
  end if;
  if p.state='deleting' or (p.id is null and op not in ('mod_queue','mod_hidden','moderate')) then
    raise sqlstate 'PT403' using message='Profile unavailable.';
  end if;
  owner_view := op='self';
  if op='find' then
    perform string_private.charge(actor,'read',60,30);
    select pr.* into p from string_private.profiles pr
      where handle_key=lower(args->>'handle' collate "C") and is_public and state='active'
        and length(args->>'handle')<=24 and string_private.valid_actor(pr.id);
    if not found then
      perform set_config('response.status','404',true);
      return jsonb_build_object('error','Profile unavailable.');
    end if;
  elsif op='directory' then
    perform string_private.charge(actor,'read',60,30);
    select coalesce(jsonb_agg(q.handle order by q.handle_key),'[]') into output
    from (select pr.handle,pr.handle_key from string_private.profiles pr
      where pr.state='active' and pr.is_public and pr.discoverable and string_private.valid_actor(pr.id)
        and pr.handle_key>left(coalesce(args->>'after',''),24)
      order by pr.handle_key limit 20) q;
    return output;
  elsif op='report' then
    perform string_private.charge(actor,'report',86400,5);
    select pr.* into p from string_private.profiles pr where handle_key=lower(args->>'handle' collate "C")
      and is_public and state='active' and id<>actor and string_private.valid_actor(pr.id);
    if p.id is null or coalesce(args->>'kind','') not in ('avatar','handle','profile')
      or coalesce(args->>'reason','') not in ('hate','sexual','violence','impersonation','other') then
      raise sqlstate 'PT400' using message='Report unavailable.';
    end if;
    if args->>'kind'='avatar' and (p.avatar is null or p.avatar::text is distinct from args->>'avatar') then
      raise sqlstate 'PT409' using message='Refresh the profile before reporting this picture.';
    end if;
    insert into string_private.mod_queue(target,reporter,kind,revision,reason)
    values(p.id,actor,args->>'kind',case args->>'kind' when 'avatar' then p.avatar::text
      when 'profile' then md5(jsonb_build_array(p.handle,p.avatar,
        (select payload from string_private.shared_stats where owner=p.id))::text)
      else p.handle_key end,args->>'reason')
    on conflict do nothing;
    if not found then return jsonb_build_object('error','This content already has your open report.'); end if;
    return '{}'::jsonb;
  elsif op in ('mod_queue','mod_hidden','moderate') then
    mod_ok := (auth.jwt()->>'aal'='aal2') and exists(select 1 from string_private.mods where id=actor)
      and exists(select 1 from auth.sessions where id::text=auth.jwt()->>'session_id' and user_id=actor);
    if not coalesce(mod_ok,false) then raise sqlstate 'PT403' using message='Moderator sign-in required.'; end if;
    if op='mod_hidden' then
      select coalesce(jsonb_agg(q order by q.id),'[]') into output from (
        select m.id,m.kind,m.target,m.revision,m.reason,pr.handle
        from string_private.profiles pr join string_private.mod_queue m on m.id=pr.hide_case
        where pr.state='hidden' and m.id>coalesce((args->>'after')::bigint,0)
        order by m.id limit 20
      ) q;
      return output;
    end if;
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
    select pr.* into p from string_private.profiles pr join string_private.mod_queue m on m.target=pr.id
      where m.id=(args->>'id')::bigint for update of pr;
    select * into entry from string_private.mod_queue where id=(args->>'id')::bigint
      and (resolved_at is null or decision='restore') for update;
    if not found then raise sqlstate 'PT409' using message='Review already closed.'; end if;
    case decision
      when 'approve_picture' then
        if entry.reason<>'new picture' or p.pending_avatar::text is distinct from entry.revision then raise sqlstate 'PT409'; end if;
        update string_private.profiles set avatar=p.pending_avatar,pending_avatar=null where id=p.id;
      when 'remove_picture' then
        if entry.kind<>'avatar' then raise sqlstate 'PT400'; end if;
        if entry.revision is distinct from p.avatar::text and entry.revision is distinct from p.pending_avatar::text then
          raise sqlstate 'PT409' using message='Picture is no longer current.';
        end if;
        update string_private.profiles set
          avatar=case when avatar::text=entry.revision then null else avatar end,
          pending_avatar=case when pending_avatar::text=entry.revision then null else pending_avatar end where id=p.id;
      when 'allow_handle' then
        if entry.kind<>'handle_review' then raise sqlstate 'PT400'; end if;
        insert into string_private.name_exceptions values(p.id,lower(entry.revision collate "C")) on conflict do nothing;
      when 'require_rename' then
        if entry.kind<>'handle' then raise sqlstate 'PT400'; end if;
        if p.handle_key is distinct from entry.revision then raise sqlstate 'PT409'; end if;
        update string_private.profiles set handle=null,handle_changed_at=null,is_public=false,discoverable=false,
          consent='{}',generation=generation+1,publisher=null where id=p.id;
        delete from string_private.shared_stats where owner=p.id;
      when 'hide' then
        if p.state<>'active' then raise sqlstate 'PT409'; end if;
        update string_private.profiles set state='hidden',hide_case=entry.id,is_public=false,discoverable=false,
          generation=generation+1,publisher=null,consent='{}' where id=p.id;
        delete from string_private.shared_stats where owner=p.id;
      when 'restore' then
        if p.state<>'hidden' or p.hide_case is distinct from entry.id then raise sqlstate 'PT409'; end if;
        update string_private.profiles set state='active',hide_case=null where id=p.id;
      when 'dismiss' then null;
      else raise sqlstate 'PT400';
    end case;
    if entry.reason='new picture' and decision in ('dismiss','hide') then
      update string_private.profiles set pending_avatar=null where id=p.id and pending_avatar::text=entry.revision;
    end if;
    update string_private.mod_queue set resolved_at=now() where id=entry.id;
    insert into string_private.audit(moderator,target,action) values(actor,p.id,decision);
    return '{}'::jsonb;
  elsif op<>'self' then
    owner_view := true;
    select pr.* into p from string_private.profiles pr where pr.id=actor for update;
    if p.state='deleting' or not string_private.valid_actor(actor) then raise sqlstate 'PT403'; end if;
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

create or replace function public.string_media(actor uuid, op text, args jsonb default '{}') returns jsonb
language plpgsql security definer set search_path='' as $$
declare p string_private.profiles; subject_id uuid; revision uuid; removed uuid[]; mod_view boolean;
begin
  if not string_private.verified_user(actor) or not string_private.assured(actor,args->>'aal') then raise sqlstate 'PT403'; end if;
  if op not in ('delete','delete_attempt') and not string_private.valid_actor(actor) then raise sqlstate 'PT403'; end if;
  if op='image' then
    mod_view := coalesce(args->>'aal'='aal2',false) and exists (select 1 from string_private.mods where id=actor)
      and exists (select 1 from auth.sessions where id::text=args->>'session' and user_id=actor);
    select pr.* into p from string_private.profiles pr where id=actor;
    if p.state='deleting' or (p.id is null and not mod_view) then raise sqlstate 'PT403'; end if;
    perform string_private.charge(actor,'image',60,30);
    subject_id := (args->>'owner')::uuid;
    revision := (args->>'revision')::uuid;
    select pr.* into p from string_private.profiles pr where id=subject_id;
    if p.id is null or p.state='deleting' or revision is null or not string_private.valid_actor(p.id) or not (
      (p.state='active' and p.is_public and revision=p.avatar)
      or (actor=p.id and revision in (p.avatar,p.pending_avatar))
      or (mod_view and revision in (p.avatar,p.pending_avatar))
    ) is true then return 'null'::jsonb; end if;
    return to_jsonb(p.id::text || '/' || revision::text || '.jpg');
  end if;
  select pr.* into p from string_private.profiles pr where id=actor for update;
  if p.id is null then raise sqlstate 'PT403'; end if;
  if op='delete' then
    update string_private.profiles set state='deleting',hide_case=null,is_public=false,discoverable=false,consent='{}',
      publisher=null,generation=generation+1 where id=actor and state<>'deleting';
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
    update string_private.mod_queue set resolved_at=now() where target=actor and reason='new picture' and resolved_at is null;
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

create or replace function public.string_profile_maintenance(actor uuid, actor_session uuid) returns jsonb
language plpgsql security definer set search_path='' as $$
begin
  if not string_private.valid_actor(actor)
    or not exists(select 1 from string_private.mods where id=actor)
    or not exists(select 1 from auth.sessions where id=actor_session and user_id=actor) then
    raise sqlstate 'PT403' using message='Moderator sign-in required.';
  end if;
  perform string_private.charge(actor,'maintenance',60,5);
  delete from string_private.mod_queue where id in (
    select q.id from string_private.mod_queue q where q.resolved_at<now()-interval '90 days'
      and not exists (select 1 from string_private.profiles p where p.hide_case=q.id)
    order by resolved_at limit 200
  );
  delete from string_private.audit where id in (
    select id from string_private.audit where at<now()-interval '90 days' order by at limit 200
  );
  -- Storage bytes must be removed through the Storage API. Only old orphaned
  -- revisions are returned. An unfinished current upload gets a grace period.
  return (
    select coalesce(jsonb_agg(name),'[]') from (
      select s.name from storage.objects s
      left join string_private.profiles p on p.id =
        case when split_part(s.name,'/',1) ~ '^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$'
        then split_part(s.name,'/',1)::uuid end
      where s.bucket_id='string-avatars' and s.created_at < now()-interval '1 hour'
        and s.name is distinct from (p.id::text||'/'||p.avatar::text||'.jpg')
        and s.name is distinct from (p.id::text||'/'||p.pending_avatar::text||'.jpg')
      order by s.created_at,s.name limit 100
    ) orphaned
  );
end $$;
revoke execute on function public.string_profile_maintenance(uuid,uuid) from public,anon,authenticated;
grant execute on function public.string_profile_maintenance(uuid,uuid) to service_role;
