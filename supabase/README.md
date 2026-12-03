# Optional String profiles

The native player includes the offline Profile page. To enable its online account controls, build with `STRING_SUPABASE_URL` and `STRING_SUPABASE_KEY` set to the project origin and publishable client key. Hosted builds accept HTTPS Supabase project origins and publishable keys. Debug builds also accept a loopback development project. The account UI stays local in smoke mode and in alternate data folders.

## Local verification

1. Start Docker, then run `npx --yes supabase@2.81.3 start --agent=no` from the repository root. This is a separate disposable stack on ports 56320–56324.
2. Rebuild the local database with `npx --yes supabase@2.81.3 db reset --local --no-seed --agent=no` and run `npx --yes supabase@2.81.3 test db --local --agent=no`.
3. Serve `profile-media` through the Supabase CLI. Pipe the JSON output from local `supabase status -o json` directly to `node supabase/tests/profile-api.mjs <256x256-fixture.jpg>`. Use a generated JPEG. The script checks that the configured project is on loopback before creating and deleting test users. Keep the status output private.
4. Run the native workspace tests under `native` and the existing `tests/native-lyrics-stats-smoke.js` from the repo root. Use disposable profiles. For an interactive local Auth test, use a dedicated Windows test user and debug build pointed at the local stack.

## Hosted rollout

- Confirm Free billing and project quota in the dashboard. Review the schema migration and run Security and Performance Advisors before enabling signup. Keep discovery off. Start with a small group of test users.
- Configure an explicitly approved SMTP sender, copy the templates in this directory into Auth for confirmation and recovery, and verify code delivery. Configure the hosted Auth settings to match the local password and rate limit choices. Use a 15 minute JWT lifetime and disable anonymous Auth and unused providers.
- Keep Supabase's **Allow new users to sign up** off during a private pilot. Invite each test user in the dashboard and add their Auth UUID to `string_private.pilot_members`. The migration also defaults `string_private.pilot_settings.open_to_verified_users` to false. Both gates require an explicit rollout decision before public registration.
- Deploy the versioned migration, then the avatar Edge Function. The function authenticates every request with Supabase Auth before using Storage. Its JWT gateway setting permits the function to do that verification itself. Leave built-in service credentials in the server environment.
- Enroll a dedicated pilot moderator in TOTP with `tools/profile-moderation.ps1 -Command Enroll`, then grant that account the `string_private.mods` role row by UUID using the trusted dashboard. The script supports `Queue`, `Picture` and `Decide`. Use `Hidden` to find the current case ID for restoring a hidden profile. Both lists accept a cursor in `-After`. The CLI works before the moderator creates a desktop profile.
- Review the username rules with the first moderator and assign someone to the report queue. Pending new pictures stay private until approved. Run the moderator script’s `Maintain` action during routine queue reviews. It removes old unreferenced pictures in bounded batches and prunes closed reports and moderation audit history after 90 days. After public signup, monitor active avatars, egress, database size, repeated signup/recovery and the moderation queue.

## Private Windows build

With the hosted origin and publishable key configured as build variables, build `string-app` with Cargo's `profile-pilot` feature. This build requires `--data <disposable directory>`, uses its own window identity and keeps credentials separate for each pilot directory. Use generated tracks and separate folders for the moderator and the second account. A normal release build omits the `profile-pilot` feature.

## Data and access notes

Private account and moderation tables use RLS and explicit grants. Client access is through the checked profile RPC and the private picture gateway. Account changes, approved avatar reads, and statistics sharing are observable in the local policy and API tests.

The picture gateway strips camera metadata when serving stored JPEGs and uses versioned cache validators. Legacy originals remain in the private bucket until picture removal, account erasure or cleanup of a superseded revision.

Publishing copies at most one typed stats snapshot, with up to five labels per ranking. The published total and period values use rounded minutes. Some older profiles mix phone and desktop rankings, so their ranking categories stay empty when String cannot separate them. Library data and individual plays remain local.

Account deletion hides the profile and clears the shared summary before removing avatars and the Auth account. An interrupted deletion can be resumed after sign-in. Previously enrolled users removed from a closed pilot can still sign in to delete their existing accounts. Removing a pilot member also unlists their profile and clears their publishing consent and shared statistics. Accounts with a verified authenticator must complete MFA to use profile and media operations. There is no online account requirement for playing music.

The optional hosted fixture test removes its temporary moderator authenticator at the end. When `STRING_QA_TOTP_FILE` is set for desktop testing, the test keeps the disposable factor at that path for the desktop check and fixture cleanup. Keep that file and the login fixture in private scratch space through cleanup, then remove them.
