begin;
create extension if not exists pgtap with schema extensions;
select no_plan();

insert into auth.users(id,email,email_confirmed_at) values
  ('00000000-0000-0000-0000-000000000011','owner@example.invalid',now()),
  ('00000000-0000-0000-0000-000000000012','reader@example.invalid',now()),
  ('00000000-0000-0000-0000-000000000013','mod@example.invalid',now());
insert into string_private.pilot_members select id from auth.users where id in
  ('00000000-0000-0000-0000-000000000011','00000000-0000-0000-0000-000000000012','00000000-0000-0000-0000-000000000013');
insert into string_private.mods values ('00000000-0000-0000-0000-000000000013');
insert into auth.sessions(id,user_id) values
  ('00000000-0000-0000-0000-000000000014','00000000-0000-0000-0000-000000000013');

select set_config('request.jwt.claims','{"sub":"00000000-0000-0000-0000-000000000011","aal":"aal1"}',true);
select is(public.string_profile('self')->>'state','active','owner starts active');
select is(public.string_profile('handle','{"handle":"PrivacyFlow"}')->>'handle','PrivacyFlow','owner selects handle');
select is(public.string_profile('visibility','{"public":true,"discoverable":true}')->>'public','true','owner opts into discovery');
select is(public.string_profile('consent','{"fields":["total"]}')->>'fields','["total"]','only selected field is shared');
select public.string_profile('publisher','{"device":"01234567890123456789012345678901"}');
select public.string_profile('sync','{"device":"01234567890123456789012345678901","generation":2,"summary":{"total":24}}');
select public.string_media('00000000-0000-0000-0000-000000000011','avatar',
  '{"revision":"00000000-0000-0000-0000-000000000015"}');

select set_config('request.jwt.claims','{"sub":"00000000-0000-0000-0000-000000000013","aal":"aal2","session_id":"00000000-0000-0000-0000-000000000014"}',true);
select is(public.string_profile('mod_queue')->0->>'reason','new picture','fresh moderator can open queue without desktop onboarding');
select is(public.string_media('00000000-0000-0000-0000-000000000013','image',
  '{"owner":"00000000-0000-0000-0000-000000000011","revision":"00000000-0000-0000-0000-000000000015","aal":"aal2","session":"00000000-0000-0000-0000-000000000014"}')#>>'{}',
  '00000000-0000-0000-0000-000000000011/00000000-0000-0000-0000-000000000015.jpg','fresh moderator can review the pending picture');
select public.string_profile('moderate',jsonb_build_object('id',public.string_profile('mod_queue')->0->'id','decision','dismiss'));
select is((select pending_avatar from string_private.profiles where handle='PrivacyFlow'),null::uuid,'dismissal clears pending picture');
select public.string_media('00000000-0000-0000-0000-000000000011','avatar',
  '{"revision":"00000000-0000-0000-0000-000000000016"}');
select public.string_profile('moderate',jsonb_build_object('id',public.string_profile('mod_queue')->0->'id','decision','approve_picture'));

select set_config('request.jwt.claims','{"sub":"00000000-0000-0000-0000-000000000012","aal":"aal1"}',true);
select public.string_profile('self');
select is(public.string_profile('find','{"handle":"Missing"}')->>'error','Profile unavailable.','missing lookup returns a harmless response');
select is(current_setting('response.status'),'404','missing lookup sets HTTP 404');
select is((select hits from string_private.rate where owner='00000000-0000-0000-0000-000000000012' and operation='read'),1,'a missed lookup consumes read budget');
select is(public.string_media('00000000-0000-0000-0000-000000000012','image',
  '{"owner":"00000000-0000-0000-0000-000000000011","revision":"00000000-0000-0000-0000-000000000015"}'),
  'null'::jsonb,'dismissed picture is unavailable');
select is((select hits from string_private.rate where owner='00000000-0000-0000-0000-000000000012' and operation='image'),1,'a missing image consumes its budget');
update auth.users set banned_until=now()+interval '1 hour' where id='00000000-0000-0000-0000-000000000011';
select is(public.string_profile('find','{"handle":"PrivacyFlow"}')->>'error','Profile unavailable.','banned profile and stats disappear from exact lookup');
select ok(not (public.string_profile('directory') ? 'PrivacyFlow'),'banned account disappears from directory');
select is(public.string_media('00000000-0000-0000-0000-000000000012','image',
  '{"owner":"00000000-0000-0000-0000-000000000011","revision":"00000000-0000-0000-0000-000000000016"}'),
  'null'::jsonb,'banned account picture disappears');
update auth.users set banned_until=null where id='00000000-0000-0000-0000-000000000011';
select is(public.string_profile('report','{"handle":"PrivacyFlow","kind":"profile","reason":"other"}'),'{}'::jsonb,'profile report enters queue');
select is(public.string_profile('report','{"handle":"PrivacyFlow","kind":"profile","reason":"other"}')->>'error',
  'This content already has your open report.','duplicate pending report is explained');
select set_config('request.jwt.claims','{"sub":"00000000-0000-0000-0000-000000000011","aal":"aal1"}',true);
select public.string_profile('revoke','{"fields":["total"]}');
select set_config('request.jwt.claims','{"sub":"00000000-0000-0000-0000-000000000012","aal":"aal1"}',true);
select is(public.string_profile('report','{"handle":"PrivacyFlow","kind":"profile","reason":"other"}'),'{}'::jsonb,'updated public content accepts a new report');
select public.string_profile('report','{"handle":"PrivacyFlow","kind":"avatar","reason":"other","avatar":"00000000-0000-0000-0000-000000000016"}');
delete from auth.users where id='00000000-0000-0000-0000-000000000012';
select is((select count(*) from string_private.mod_queue where revision='00000000-0000-0000-0000-000000000016' and reporter is null),
  2::bigint,'deleting a reporter retains the anonymous report alongside automatic approval');

select set_config('request.jwt.claims','{"sub":"00000000-0000-0000-0000-000000000013","aal":"aal2","session_id":"00000000-0000-0000-0000-000000000014"}',true);
select public.string_profile('moderate',jsonb_build_object('id',public.string_profile('mod_queue')->0->'id','decision','hide'));
select is(jsonb_array_length(public.string_profile('mod_hidden')),1,'ongoing suspension is available to moderator');
update string_private.mod_queue set resolved_at=now()-interval '91 days' where resolved_at is not null;
select public.string_profile_maintenance('00000000-0000-0000-0000-000000000013','00000000-0000-0000-0000-000000000014');
select is(jsonb_array_length(public.string_profile('mod_hidden')),1,'ongoing suspension survives retention');
select throws_ok($q$select public.string_profile('moderate',jsonb_build_object('id',public.string_profile('mod_queue')->0->'id','decision','restore'))$q$,
  'PT409',null,'another report cannot reverse this suspension');
select public.string_profile('moderate',jsonb_build_object('id',public.string_profile('mod_hidden')->0->'id','decision','restore'));
select is(jsonb_array_length(public.string_profile('mod_hidden')),0,'restoring the current case ends suspension');
select set_config('request.jwt.claims','{"sub":"00000000-0000-0000-0000-000000000011","aal":"aal1"}',true);
select public.string_profile('visibility','{"public":true,"discoverable":true}');
select public.string_profile('consent','{"fields":["total"]}');
select public.string_profile('publisher','{"device":"01234567890123456789012345678901"}');
update string_private.rate set window_start=now()-interval '2 days' where operation='stats' and owner='00000000-0000-0000-0000-000000000011';
select public.string_profile('sync',jsonb_build_object('device','01234567890123456789012345678901',
  'generation',public.string_profile('self')->'generation','summary','{"total":30}'::jsonb));
delete from string_private.pilot_members where id='00000000-0000-0000-0000-000000000011';
select is(public.string_profile('self')->>'state','restricted','withdrawn member can reach erasure controls');
select ok(not (public.string_profile('self') ? 'handle'),'restricted profile returns only deletion status');
select ok((select not is_public and not discoverable and cardinality(consent)=0 from string_private.profiles where handle='PrivacyFlow'),
  'withdrawal removes public visibility and consent');
select ok(not exists (select 1 from string_private.shared_stats where owner='00000000-0000-0000-0000-000000000011'),
  'withdrawal deletes the previously shared snapshot');
select public.string_media('00000000-0000-0000-0000-000000000011','delete_attempt');
select public.string_media('00000000-0000-0000-0000-000000000011','delete');
select is(public.string_profile('self')->>'state','deleting','a fresh sign-in after an interrupted deletion returns recovery status');
select ok(not (public.string_profile('self') ? 'summary'),'pending deletion discloses only its status');
select * from finish();
rollback;
