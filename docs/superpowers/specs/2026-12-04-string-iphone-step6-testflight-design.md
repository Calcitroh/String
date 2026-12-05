# String for iPhone, milestone 6: TestFlight

A short design for milestone 6 of [String for iPhone](2026-12-03-string-iphone-design.md) ("Builds and installs").
The Apple Developer membership is approved, so the phone app can now reach a real iPhone.

## Why

Everything so far runs in GitHub's simulators. Trying milestone 4 (likes, playlists and listening from the phone) and
everything after it needs the app on the person's iPhone, and with no Mac, TestFlight is the only way there.

## Goals

- A GitHub workflow that builds String for iPhone for real iPhones, signs it and uploads it to TestFlight, where the
  person installs it as an internal tester and gets later builds by themselves (TestFlight's automatic updates).
- Started by hand from the work branch; once a month by itself when the iPhone work is on `main`.
- The app knows when its build stops working (TestFlight builds last 90 days) and says so in good time.

## Non-goals

- The App Store, external testers, Beta App Review.
- Any build or signing on the person's PC. Everything runs on GitHub's Macs.

## Anti-goals

- **The membership holder's legal name never appears in public.** It is in every signing certificate's name and
  inside every signed build. The repository is public, so its workflow logs and artifacts are public: this workflow
  keeps no artifacts, and nothing that signing tools print reaches the log unfiltered.
- No certificate files or keys in the repository, and none printed. A signed build never leaves the build machine
  except to Apple.
- Nothing half-built arrives on the phone by itself: a push never uploads.

## Approaches

1. **Cloud signing with an App Store Connect API key (picked).** Since Xcode 13, `xcodebuild -exportArchive` with
   `-allowProvisioningUpdates` and an API key (`-authenticationKeyPath`, `-authenticationKeyID`,
   `-authenticationKeyIssuerID`) signs with a distribution certificate Apple keeps for the team ("cloud-managed")
   and makes the App Store profile itself; with `destination` `upload` in the export options it also uploads. One
   secret file (the key), no certificate to make, renew or store. The key must be a **team** key (individual keys
   can't use the provisioning parts of the API) with the **Admin** role (Apple's forums report cloud signing refused
   for Developer and App Manager keys).
2. **A distribution certificate (.p12) and profile in secrets.** Needs a certificate request made with OpenSSL on
   the PC, a private key handled by hand, a profile renewed every year, and two more secrets that carry the legal
   name. Kept only as the fallback if Apple refuses cloud signing for this team.
3. **Xcode Cloud.** Its logs are private, but setting it up starts in Xcode on a Mac, and it would rebuild String's
   decoder (Rust) outside the pipeline that already works. Not possible without a Mac.

## Design

### The workflow (`.github/workflows/testflight.yml`)

- **On a push to `iphone` that touches the workflow or its scripts:** a dry run with no secrets: builds the decoder,
  makes the project and archives String for real iPhones without signing. It proves the device build and lets GitHub
  know the workflow (a workflow can be started on another branch only once it has run).
- **By hand (`workflow_dispatch`):** archive, sign, upload. Until the iPhone work is on `main`, GitHub shows no
  "Run workflow" button for it; the person asks Claude, which starts it on the work branch with the GitHub CLI.
- **Monthly (`schedule`):** in the file from the start, but GitHub runs schedules only from `main`, so it starts
  working when the iPhone work is merged. GitHub stops schedules in a public repository after 60 days without
  activity; the app's own warning covers that.
- Same Mac image as `ios.yml` (`macos-26-intel`). Uploads never cancel each other (`cancel-in-progress: false`).
- **Secrets:** `ASC_KEY` (the key file's text), `ASC_KEY_ID`, `ASC_ISSUER_ID`, `APPLE_TEAM_ID`, `STRING_BUNDLE_ID`,
  and `SIGNER_NAME` (the name as it appears on the certificate, used only to blank it out of the log; GitHub hides
  every secret's value wherever it would appear). The review made `SIGNER_NAME` required: in an individual
  membership Xcode's errors can name the team, which is that name, with no certificate label in front for a pattern
  to catch. Repository secrets: only the owner can push, runs for other people's pull requests never get secrets,
  and a dry run's step isn't handed them. The key is written to the runner's temporary folder and
  deleted at the end, also when a step fails.
- **Build settings** go into `ios/Config/Local.xcconfig`, written on the runner and never committed: bundle id, team,
  `CURRENT_PROJECT_VERSION` = the workflow's run number, `STRING_BUILD_DATE` = the run's date (UTC). The version
  (`MARKETING_VERSION`) stays as written in `Base.xcconfig` and is raised by hand.
- **Signing:** the archive is built without signing (`CODE_SIGNING_ALLOWED=NO`) and the export signs it in the
  cloud, so nothing is created in the account per run. If the first real run shows Apple refusing that (an archive
  without entitlements), the archive signs automatically with the same key instead, and the job removes the
  development certificate it made through the App Store Connect API, so they don't pile up. Which one stays is
  ledgered; nothing else changes.
- **Export options** (written on the runner): `method` `app-store-connect`, `destination` `upload`, `signingStyle`
  `automatic`, `teamID`, `manageAppVersionAndBuildNumber` false (so the build number stays the run number),
  `uploadSymbols` true.
- **What the log shows:** `ios/ci/quiet.py` runs each signing-related command (archive, export) with all its output
  in a file in the runner's temporary folder. On success it prints one line ("Archived", "Uploaded build 12"). On
  failure it prints the error and warning lines, with signing identities (anything after `Apple Distribution:`,
  `Apple Development:`, `iPhone Distribution:`, `iPhone Developer:`), the Team ID, e-mail addresses and
  `SIGNER_NAME` blanked. That file is never uploaded. Tested by `ios/ci/test_quiet.py` (run in the workflow, as the
  fake hub's tests are). No step runs `codesign -dv` or anything else that prints a certificate's name; a check of
  the signed app's entitlements prints only their keys.

### Changes to the app

- **Info.plist:** `ITSAppUsesNonExemptEncryption` false. The app's only encryption is iOS's own HTTPS; CryptoKit is
  used for hashing (Navidrome's sign-in token, file names), which export rules exempt. Without it, every build waits
  for a compliance answer in App Store Connect.
- **Privacy manifest** (`String/PrivacyInfo.xcprivacy`), which uploads need for "required reason" APIs: UserDefaults
  (`CA92.1`), file timestamps (`C617.1`, files in the app's own container), and system boot time (`35F9.1`) if the
  decoder's Rust code links `mach_absolute_time`. No tracking, no collected data (the library goes only to the
  person's own PC). `ios/ci/check-privacy.py` lists the required-reason symbols in the built app and fails the run
  if one isn't declared, so a later dependency can't break uploads unnoticed.
- **The build's date:** `StringBuildDate` in Info.plist from `STRING_BUILD_DATE`; empty in simulator builds.
  Settings shows the build number, its date and the day it stops working (date + 90 days). From 14 days before
  that, Home shows a quiet line in the look of the "changes will reach String" note: "This build stops working on 4
  March. Ask for a new one before then." Simulator builds show neither. A launch argument sets a made-up build date
  so the screenshot run shows both (and checks they stay dark).
- The app icon (1024 px, no transparency) and the launch screen already meet the upload checks.

### What only the person does

Each step as numbered clicks in the plan's hand-over, done once:

1. **Signed in as the membership's Apple Account** (App Store Connect and the developer site): request App Store
   Connect API access if it asks (Users and Access → Integrations); register the bundle id (Certificates,
   Identifiers & Profiles → Identifiers → +, an explicit App ID); add the person's own Apple Account in Users and
   Access with the Admin role. In an individual membership, added users don't reach Certificates, Identifiers &
   Profiles, so the bundle id is registered here.
2. **Signed in as themselves:** accept the invitation; create the app in App Store Connect (New App: iOS, a name of
   up to 30 characters that no other app on the App Store uses, English, the bundle id, any SKU). The home screen
   still says "String": the name there comes from the app, not App Store Connect. Then a team API key with the Admin
   role (Users and Access → Integrations → App Store Connect API → Team Keys), downloaded once.
3. **On GitHub:** the secrets above, pasted into Settings → Secrets and variables → Actions.
4. **Then:** ask for the first build; in App Store Connect, add themselves to an internal testing group with
   automatic distribution; install TestFlight on the iPhone and accept the invitation.

If an Admin user can't make team keys in this membership, step 2's key is made in step 1 instead.

## Left to the builder

The exact layout of the expiry line and the Settings rows (within the look, checked on screenshots); how `quiet.py`
matches lines; the order of the workflow's steps; whether the dry run shares a job with the real one.

## Testing

- `test_quiet.py`: made-up logs with certificate names, a Team ID, e-mail addresses and a `SIGNER_NAME` come out
  blanked, and the error lines survive.
- `check-privacy.py`: its own tests with made-up symbol lists; and it runs on every build.
- XCTest: the expiry date (90 days on), the warning's first day (14 days before), no warning without a build date.
- Dry run on every push touching the workflow; screenshots with the made-up build date.
- The first real upload proves the signing path; the person installs it from TestFlight.
