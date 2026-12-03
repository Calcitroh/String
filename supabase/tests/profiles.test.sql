begin;
create extension if not exists pgtap with schema extensions;
select plan(32);
select has_table('string_private', 'profiles', 'Profile data resides outside the REST schema');
select has_table('string_private', 'mod_queue', 'Reports and approval work have private storage');
select ok(not has_schema_privilege('anon', 'string_private', 'USAGE'), 'Anonymous role cannot use private schema');
select ok(not has_table_privilege('authenticated', 'string_private.profiles', 'UPDATE'), 'Client cannot bypass profile validation');
select ok(not has_table_privilege('authenticated', 'string_private.shared_stats', 'SELECT'), 'Client reads stats through the publication check');
select ok(not has_function_privilege('anon', 'public.string_profile(text,jsonb)', 'EXECUTE'), 'Guests cannot query online profiles');
select ok(not has_function_privilege('authenticated', 'public.string_media(uuid,text,jsonb)', 'EXECUTE'), 'Media authorizer is server only');
select ok((select not public from storage.buckets where id = 'string-avatars'), 'Avatar bucket is private');
select ok((select file_size_limit <= 65536 from storage.buckets where id = 'string-avatars'), 'Avatar bucket enforces a size limit');
select ok((select relrowsecurity from pg_class where oid = 'string_private.profiles'::regclass), 'Profiles enable RLS');
select ok((select relrowsecurity from pg_class where oid = 'string_private.shared_stats'::regclass), 'Statistics enable RLS');
select ok((select relrowsecurity from pg_class where oid = 'string_private.mod_queue'::regclass), 'Moderation enables RLS');
insert into auth.users(id,email,email_confirmed_at)
values ('00000000-0000-0000-0000-000000000001','one@example.invalid',now()),
       ('00000000-0000-0000-0000-000000000002','two@example.invalid',now()),
       ('00000000-0000-0000-0000-000000000003','outside@example.invalid',now());
insert into string_private.pilot_members values
 ('00000000-0000-0000-0000-000000000001'),
 ('00000000-0000-0000-0000-000000000002');
select ok(not (select open_to_verified_users from string_private.pilot_settings), 'Hosted admission defaults closed');
set local role authenticated;
set local request.jwt.claim.sub = '00000000-0000-0000-0000-000000000003';
select throws_ok($q$select public.string_profile('self')$q$,'PT403','Verify your email first.','Verified account outside the pilot cannot create a profile');
set local request.jwt.claim.sub = '00000000-0000-0000-0000-000000000001';
select is(public.string_profile('self')->>'public','false','Accounts start private');
select is(public.string_profile('handle','{"handle":"June"}')->>'handle','June','Owner claims a username');
set local request.jwt.claim.sub = '00000000-0000-0000-0000-000000000002';
select is(public.string_profile('self')->>'fields','[]','No statistics selected by default');
select is(public.string_profile('handle','{"handle":"june"}')->>'error','That username is unavailable.','Canonical names are unique');
select throws_ok($q$select public.string_profile('find','{"handle":"June"}')$q$,'PT404','Profile unavailable.','Private profiles stay private');
set local request.jwt.claim.sub = '00000000-0000-0000-0000-000000000001';
select is(public.string_profile('visibility','{"public":true}')->>'public','true','Owner can make profile public');
select is(public.string_profile('consent','{"fields":["total"]}')->>'fields','["total"]','Owner enables one category');
select is(public.string_profile('publisher','{"device":"01234567890123456789012345678901"}')->>'generation','2','Publisher assigned');
select is(public.string_profile('sync','{"device":"01234567890123456789012345678901","generation":2,"summary":{"total":14}}')->'summary'->>'total','14','Only selected aggregate published');
set local request.jwt.claim.sub = '00000000-0000-0000-0000-000000000002';
select is(public.string_profile('find','{"handle":"june"}')->'summary'->>'total','14','Second user sees explicitly shared aggregate');
set local request.jwt.claim.sub = '00000000-0000-0000-0000-000000000001';
select is(public.string_profile('consent','{"fields":[]}')->>'summary','{}','Revoking last field removes the summary');
select throws_ok($q$select public.string_profile('sync','{"device":"01234567890123456789012345678901","generation":2,"summary":{"total":14}}')$q$,
 'PT409','Refresh publishing permissions.','Old publishing device cannot restore revoked data');
set local request.jwt.claim.sub = '00000000-0000-0000-0000-000000000002';
select ok(not (public.string_profile('directory','{"after":"jun"}') ? 'June'), 'Public profiles stay out of People until the owner opts in');
set local request.jwt.claim.sub = '00000000-0000-0000-0000-000000000001';
select is(public.string_profile('visibility','{"public":true,"discoverable":true}')->>'discoverable','true','Owner can opt into People');
set local request.jwt.claim.sub = '00000000-0000-0000-0000-000000000002';
select ok(public.string_profile('directory','{"after":"jun"}') ? 'June', 'People shows the opted-in username to another pilot member');
select ok(not (public.string_profile('directory','{"after":"june"}') ? 'June'), 'People pagination skips its last username');
set local request.jwt.claim.sub = '00000000-0000-0000-0000-000000000001';
select is(public.string_profile('visibility','{"public":false}')->>'discoverable','false','Making a profile private also delists it');
set local request.jwt.claim.sub = '00000000-0000-0000-0000-000000000002';
select ok(not (public.string_profile('directory','{"after":"jun"}') ? 'June'), 'People stops listing a profile after it becomes private');
reset role;
select * from finish();
rollback;
