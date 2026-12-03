create index string_reports_closed on string_private.mod_queue(resolved_at)
  where resolved_at is not null;
create index string_audit_age on string_private.audit(at);

create function public.string_profile_maintenance(actor uuid, actor_session uuid) returns jsonb
language plpgsql security definer set search_path='' as $$
begin
  if not string_private.valid_actor(actor)
    or not exists(select 1 from string_private.mods where id=actor)
    or not exists(select 1 from auth.sessions where id=actor_session and user_id=actor) then
    raise sqlstate 'PT403' using message='Moderator sign-in required.';
  end if;
  perform string_private.charge(actor,'maintenance',60,5);
  delete from string_private.mod_queue where id in (
    select id from string_private.mod_queue where resolved_at<now()-interval '90 days'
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
