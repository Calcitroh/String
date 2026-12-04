# String for iPhone, milestone 6: TestFlight Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A GitHub workflow builds String for iPhone for real iPhones, has Apple sign it in the cloud and uploads it
to TestFlight, with nothing that names the membership holder reaching the public log; the app knows when its build
stops working.

**Architecture:** `.github/workflows/testflight.yml` runs `ios/ci/testflight.sh` on GitHub's Mac. On a push it is a
dry run without secrets (an unsigned archive for iPhones); started by hand (and monthly, once on `main`) it archives
unsigned, then `xcodebuild -exportArchive` signs with the team's cloud-managed certificate through an App Store
Connect API key and uploads. Every signing command runs under `ios/ci/quiet.py`, which keeps its output in a file on
the runner and prints only a done line, or blanked error lines. `ios/ci/check-privacy.py` makes sure the app's
privacy manifest declares every "required reason" API the built app uses. The app reads its build date from
Info.plist (`BuildLife`) for Settings and a warning on Home.

**Tech Stack:** GitHub Actions (`macos-26-intel`, Xcode 26), bash, Python 3 (standard library only), XcodeGen,
Swift 6, SwiftUI, XCTest.

**Spec:** `docs/superpowers/specs/2026-12-04-string-iphone-step6-testflight-design.md`, part of
`docs/superpowers/specs/2026-12-03-string-iphone-design.md` ("Builds and installs").

## Global Constraints

- Nothing a signing tool prints reaches the log except through `quiet.py`. No `set -x`, no `cat` of logs or keys,
  no `codesign -d`, no artifacts in `testflight.yml`. The raw log stays in `$RUNNER_TEMP`.
- Secrets (names exact): `ASC_KEY` (the .p8 file's text), `ASC_KEY_ID`, `ASC_ISSUER_ID`, `APPLE_TEAM_ID`,
  `STRING_BUNDLE_ID`, optional `SIGNER_NAME`. Passed only as step `env:`; never in a `run:` line.
- A push never uploads. Upload only on `workflow_dispatch` and `schedule`.
- `ios/Config/Local.xcconfig` is written on the runner only (already in `.gitignore`).
- Build number = `github.run_number`; `MARKETING_VERSION` stays as `Base.xcconfig` has it.
- A build lasts 90 days from `StringBuildDate` (`yyyy-MM-dd`, UTC); Home warns from 14 days before.
- Copy: Home `This test build stops working on 4 Mar. Start a new build before then.`; Settings
  `Version 0.1.0 (12) · made 4 Dec 2026 · good until 4 Mar 2027`, or `Version 0.1.0 (1)` without a build date.
  Dates `en_GB`, UTC.
- Public files: no names, user paths or the owner's other apps; "a fresh reviewer", not a named agent. LF, lines up to
  120 characters. Python run on untrusted input with `python3 -I`.
- Builds and tests run on GitHub only; only tiny Python checks on the PC.

## Review Focus

1. The legal name printed in a shape the filter misses: JSON-escaped quotes (`\"Apple Distribution: …\"`), a
   certificate name without the team in brackets, the name split over a line in a wrapped error. Tested in Task 1.
2. A dispatch with a secret missing or empty: stops before archiving and names only the missing secrets. Task 4.
3. The key file outliving a failed step: removed by a `trap` on exit, also on failure. Task 4.
4. A required-reason API that only the device build links (Rust's std on `aarch64-apple-ios`): the check runs on the
   device archive as well as the simulator app. Tasks 2 and 4.
5. The warning's first day on a phone far from UTC, and a malformed or empty build date: no crash, no warning. Task 3.

---

### Task 1: The log filter

**Files:**
- Create: `ios/ci/quiet.py`, `ios/ci/test_quiet.py`
- Modify: `.github/workflows/ios.yml` (run the test with the fake hub's)

**Interfaces:**
- Produces: `python3 ios/ci/quiet.py --log FILE --done TEXT -- COMMAND...`: runs COMMAND with stdout and stderr
  into FILE; exit code is COMMAND's. Success prints TEXT only. Failure prints `report()` of the log, then
  `(full log kept on the build machine only)`. Functions `blank(line: str, secrets: list[str]) -> str`,
  `report(lines: list[str], secrets: list[str]) -> list[str]`, `secrets_from(env: Mapping[str, str]) -> list[str]`.

- [ ] **Step 1: Write the failing tests** (`unittest`, the style of `test_check_dark.py`; made-up name
  `Jane Q Example`, team `AB12CD34EF`):
  - `test_blanks_each_signing_identity`: for `Apple Distribution: Jane Q Example (AB12CD34EF)`, `Apple Development:
    Created via API (AB12CD34EF)`, `iPhone Distribution: Jane Q Example`,
    `iPhone Developer: Jane Q Example (AB12CD34EF)`, `Developer ID Application: Jane Q Example (AB12CD34EF)`, each
    inside `Signing Identity: "…"`: the result has no `Jane`, no `Example`, no `AB12CD34EF`, and still starts
    `Signing Identity:`.
  - `test_blanks_json_escaped`: `{"identity":"\"Apple Distribution: Jane Q Example (AB12CD34EF)\""}` has no `Jane`.
  - `test_blanks_team_id_anywhere`: with `APPLE_TEAM_ID=AB12CD34EF` in the env, `team AB12CD34EF.app.string` loses it.
  - `test_blanks_email`: `jane.example@icloud.com` → no `@icloud`.
  - `test_blanks_signer_name_and_its_words`: `SIGNER_NAME=Jane Q Example` blanks `jane q example`, `JANE`, `Example`
    (case-insensitive, whole words of 3+ letters), and leaves `Questions` and `examples` whole.
  - `test_report_keeps_only_problem_lines`: of `Build succeeded`, `error: Provisioning profile …`, `warning: x`,
    `** EXPORT FAILED **`, `Error Domain=IDEDistribution …`, keeps the last four, blanked; at most 40 lines.
  - `test_command_failure_prints_blanked_errors`: runs `quiet.py` on `python3 -c` printing the identity to stdout
    and `error: … Jane Q Example` to stderr, exiting 3: exit code 3, output has no `Jane`, the log file has the raw
    text.
  - `test_command_success_prints_done_only`: a command printing the identity and exiting 0 → output is exactly the
    done text plus newline.
- [ ] **Step 2: Run them on the PC:** `python -I ios/ci/test_quiet.py`. Expected: FAIL (`quiet.py` missing).
- [ ] **Step 3: Implement `quiet.py`.** Identity pattern: `(Apple|iPhone|Mac) (Distribution|Development|Developer)`
  or `Developer ID (Application|Installer)`, then `:` and everything up to the next `"`, `\`, `'` or line end →
  `<signing identity>`. Any `([A-Z0-9]{10})` → `(<team>)`. E-mail → `<e-mail>`. Then each secret value
  (`APPLE_TEAM_ID`, `ASC_KEY_ID`, `ASC_ISSUER_ID`, `STRING_BUNDLE_ID`, `SIGNER_NAME` and its words of 3+ letters),
  longest first → `<hidden>`. Problem lines: containing `error:`, `warning:`, `FAILED **` or `Error Domain`.
- [ ] **Step 4: Run them:** `python -I ios/ci/test_quiet.py`. Expected: OK.
- [ ] **Step 5:** add `- run: python3 ios/ci/test_quiet.py` to `ios.yml` after the fake Navidrome's test.
- [ ] **Step 6: Commit and push** (`Add the log filter for signing output`); the iPhone run is green.

### Task 2: What Apple's upload checks

**Files:**
- Create: `ios/String/Resources/PrivacyInfo.xcprivacy`, `ios/ci/check-privacy.py`, `ios/ci/test_check_privacy.py`
- Modify: `ios/project.yml` (Info.plist key; the manifest as a resource if XcodeGen doesn't copy it),
  `.github/workflows/ios.yml`

**Interfaces:**
- Produces: `python3 ios/ci/check-privacy.py APP`: reads `APP/PrivacyInfo.xcprivacy` and the undefined symbols
  (`xcrun nm -u`) of the executable named by `CFBundleExecutable` plus every `*.dylib` in APP's top folder (Debug
  simulator builds put the code in `StringPhone.debug.dylib`). Prints `privacy manifest covers: <categories>`, exit
  0; or `not declared: <category> (<symbols>)` / `no PrivacyInfo.xcprivacy in the app`, exit 1. Functions
  `used(symbols: Iterable[str]) -> dict[str, set[str]]`, `declared(manifest: dict) -> set[str]`.

- [ ] **Step 1: Write the failing tests:**
  - `test_finds_each_category`: `_$s10Foundation12UserDefaultsC…` and `_OBJC_CLASS_$_NSUserDefaults` →
    `NSPrivacyAccessedAPICategoryUserDefaults`; `_stat$INODE64`, `_fstat`, `_getattrlist`, `_NSFileModificationDate`
    → `…FileTimestamp`; `_mach_absolute_time` → `…SystemBootTime`; `_statfs`, `_NSFileSystemFreeSize` →
    `…DiskSpace`; a symbol with `activeInputModes` → `…ActiveKeyboards`.
  - `test_lookalikes_count_for_nothing`: `_status`, `_statistics`, `_fstatus`, `_mach_timebase_info` → nothing.
  - `test_reads_declared_categories`: a manifest dict with two `NSPrivacyAccessedAPITypes` entries → both.
  - `test_missing_category_fails`: `check(used, declared)` returns the undeclared category with its symbols.
  - `test_app_without_manifest_fails` (a temporary folder as APP, no `nm` needed): exit 1, the message.
- [ ] **Step 2: Run them:** `python -I ios/ci/test_check_privacy.py`. Expected: FAIL.
- [ ] **Step 3: Implement.** C functions match exactly (optional `$INODE64` suffix): FileTimestamp `stat fstat
  fstatat lstat getattrlist getattrlistbulk fgetattrlist getattrlistat`; DiskSpace `statfs statvfs fstatfs
  fstatvfs`; SystemBootTime `mach_absolute_time`. Substrings for the rest: `UserDefaults`; `ModificationDate`,
  `modificationDate`, `CreationDate`, `creationDate`; `systemUptime`; `NSFileSystemFreeSize`, `NSFileSystemSize`,
  `VolumeAvailableCapacity`, `volumeAvailableCapacity`, `VolumeTotalCapacity`; `activeInputModes`.
- [ ] **Step 4: Run them:** Expected: OK.
- [ ] **Step 5: The manifest:** `NSPrivacyTracking` false, empty `NSPrivacyTrackingDomains` and
  `NSPrivacyCollectedDataTypes`, `NSPrivacyAccessedAPITypes`: UserDefaults `CA92.1`, FileTimestamp `C617.1`,
  SystemBootTime `35F9.1`. In `project.yml`'s Info.plist properties: `ITSAppUsesNonExemptEncryption: false`, with a
  comment (iOS's HTTPS only; CryptoKit hashes for Navidrome's token and file names, which export rules exempt).
- [ ] **Step 6:** in `ios.yml`, run the test, then after the unit tests
  `python3 ios/ci/check-privacy.py ios/build/Build/Products/Debug-iphonesimulator/StringPhone.app`.
- [ ] **Step 7: Commit and push** (`Declare the APIs Apple asks about and the app's encryption`). Expected: green,
  the log says which categories are covered. If a category is found undeclared (DiskSpace, say), add it with the
  reason that fits and ledger it as a ruling. If the manifest isn't in the app, list it in `project.yml` with
  `buildPhase: resources`.

### Task 3: The build's life in the app

**Files:**
- Create: `ios/String/Main/BuildLife.swift`, `ios/StringTests/BuildLifeTests.swift`
- Modify: `ios/project.yml` (`StringBuildDate: $(STRING_BUILD_DATE)`), `ios/Config/Base.xcconfig`
  (`STRING_BUILD_DATE =`), `ios/String/Screens/SettingsScreen.swift` (replace `goodUntil`),
  `ios/String/Screens/HomeScreen.swift` (the warning line), `ios/ci/screenshots.sh`

**Interfaces:**
- Produces: `struct BuildLife: Equatable, Sendable { let made: Date; var until: Date; func warning(now: Date) ->
  String?; static func from(info: [String: Any], arguments: [String]) -> BuildLife?; static let current: BuildLife? }`.
  `-build-date yyyy-MM-dd` in the launch arguments wins over Info.plist (screenshots).

- [ ] **Step 1: Write the failing tests:**
  - `test_readsTheBuildDate`: info `["StringBuildDate": "2026-12-04"]` → `made` 2026-12-04T00:00Z, `until`
    2027-03-04T00:00Z.
  - `test_noDateMeansNoLife`: `[:]`, `""`, `"4 Dec"` → nil.
  - `test_theLaunchArgumentWins`: `["-build-date", "2026-01-10"]` with the info above → `made` 2026-01-10.
  - `test_warnsFromFourteenDaysBefore`: until 2027-03-04; at 2027-02-17T23:59:59Z nil; at 2027-02-18T00:00Z
    `This test build stops working on 4 Mar. Start a new build before then.`
- [ ] **Step 2: Push the tests with a stand-in `BuildLife` that returns nil** and see them fail in the iPhone run.
- [ ] **Step 3: Implement** with a Gregorian calendar in UTC and an `en_US_POSIX` parser. Settings: the line from
  Global Constraints (`made` and `good until` as `d MMM yyyy`). Home: `AwayLine` with `BuildLife.current?.warning(now:
  Date())`, first in the stack under the song count, in mockups too.
- [ ] **Step 4: Screenshots:** with `old=$(date -u -v-80d +%Y-%m-%d)`, add
  `shot dark-home-expiring.png -screen home -library sample -build-date "$old"` and
  `shot dark-settings-build.png -screen settings -library sample -build-date "$old"`.
- [ ] **Step 5: Commit and push** (`Show when a test build stops working`). Expected: green, the new tests pass,
  both new shots dark and showing the lines (look at them); the other shots show no warning.

### Task 4: The workflow and its dry run

**Files:**
- Create: `.github/workflows/testflight.yml`, `ios/ci/testflight.sh`

**Interfaces:**
- Consumes: `quiet.py` (Task 1), `check-privacy.py` (Task 2), `STRING_BUILD_DATE` (Task 3).
- Produces: `ios/ci/testflight.sh`, run from the repository root with env `SHIP` (`true`/`false`), `BUILD_NUMBER`,
  `RUNNER_TEMP` and the secrets. It writes `ios/Config/Local.xcconfig` (`STRING_BUNDLE_ID`, `DEVELOPMENT_TEAM`,
  `CURRENT_PROJECT_VERSION`, `STRING_BUILD_DATE` = `date -u +%Y-%m-%d`), runs `xcodegen generate`, archives with
  `-configuration Release -destination generic/platform=iOS CODE_SIGNING_ALLOWED=NO` under `quiet.py`
  (`--done "Archived build N"`), runs `check-privacy.py` on the archive's `Products/Applications/StringPhone.app`,
  and with `SHIP=true` writes the key to `$RUNNER_TEMP/key/AuthKey.p8` (mode 600, removed by `trap … EXIT`), writes
  export options and runs `xcodebuild -exportArchive -allowProvisioningUpdates -authenticationKeyPath …
  -authenticationKeyID "$ASC_KEY_ID" -authenticationKeyIssuerID "$ASC_ISSUER_ID"` under `quiet.py`
  (`--done "Uploaded build N to TestFlight. Apple processes it next; TestFlight offers it within the hour."`).

- [ ] **Step 1: The workflow:** `on: push` (branch `iphone`, paths: the workflow, `ios/ci/testflight.sh`,
  `ios/ci/quiet.py`, `ios/ci/check-privacy.py`), `workflow_dispatch`, `schedule: cron '17 6 1 * *'` (a header
  comment says it works only from `main`); `permissions: contents: read`; `concurrency: {group: testflight,
  cancel-in-progress: false}`; `macos-26-intel`, 60 minutes; steps: checkout, `brew install xcodegen`,
  `ios/ci/build-decoder.sh`, both Python tests, then `ios/ci/testflight.sh` with `SHIP: ${{ github.event_name !=
  'push' }}`, `BUILD_NUMBER: ${{ github.run_number }}` and the six secrets in `env:`. No upload step of any kind.
- [ ] **Step 2: `testflight.sh`:** `set -euo pipefail`; with `SHIP=true` and any of the five required secrets empty,
  print `Missing secrets: <names>` and exit 1 before anything else; on a dry run use `app.string.phone.dev` and no
  team. Export options (`plutil`-written plist in `$RUNNER_TEMP`): `method` `app-store-connect`, `destination`
  `upload`, `signingStyle` `automatic`, `teamID`, `manageAppVersionAndBuildNumber` false, `uploadSymbols` true,
  `testFlightInternalTestingOnly` true. Echo the team, bundle id and key ids nowhere; `::add-mask::` the team and
  bundle id anyway. Ruling (planning): no entitlements check after export, as the spec had it: with `destination`
  `upload` no signed app is left on the runner, and Apple's upload validation checks them.
- [ ] **Step 3: Push.** Expected: the TestFlight run (a dry run) prints `Archived build N` and the privacy line,
  and nothing else from xcodebuild; the iPhone run stays green. If the archive fails, its blanked errors show:
  fix and push again.
- [ ] **Step 4: A fresh reviewer** reads `quiet.py`, `testflight.sh` and `testflight.yml` against the Global
  Constraints and Review Focus items 1 to 3, before any signed run (a leak in a public log is hard to take back).
  One round and one recheck of the fixes; real-user findings fixed test-first.
- [ ] **Step 5: Commit** (`Add the TestFlight workflow, with a dry run on push`).

### Task 5: The person's setup and the first upload

**Files:** none at first; fixes as the first run needs them.

- [ ] **Step 1: Hand-over** (in chat, plain English, numbered clicks; not in the repository): the person's steps from
  the spec's "What only the person does", each with the page and button names: as the membership account, API access,
  the bundle id (an explicit App ID; Capabilities none), adding their own account as Admin; as themselves, accept, New
  App (a unique name of up to 30 characters, suggestions given), the team key (Admin), downloaded once; the five
  secrets and the optional one in Settings → Secrets and variables → Actions; the internal testing group with
  automatic distribution after the first build; TestFlight from the App Store. Wait for "done".
- [ ] **Step 2: Start it:** `gh workflow run testflight.yml --ref iphone`, then watch the run.
- [ ] **Step 3: Check the public log:** `gh run view <id> --log` searched for `Distribution:`, `Development:`,
  `Developer:` and `@`: every hit is blanked. If anything shows unblanked, delete the run's log at once
  (`gh run delete <id>`, with the person's yes given beforehand), fix `quiet.py` test-first, and run again.
- [ ] **Step 4: If the export refuses the unsigned archive** (missing entitlements, no signing identity): rule,
  ledger it, and switch the archive to automatic signing with the same key flags and `CODE_SIGN_STYLE=Automatic`,
  `DEVELOPMENT_TEAM`. Add `ios/ci/asc.py remove-made-certs SINCE` (JWT ES256 through `cryptography` in a runner venv;
  lists `/v1/certificates` of type `DEVELOPMENT` made after SINCE and deletes them), run in an `always()` step, with
  tests for the token's header and claims. Other refusals: read the blanked errors, fix, run again.
- [ ] **Step 5: Done when** App Store Connect shows the build, the person installs it from TestFlight, and Settings
  on the phone shows its build number, date and "good until". Ledger the run id and the signing path that stayed.

### Task 6: Notes for whoever comes next

**Files:**
- Modify: `DEVELOPING.md`

- [ ] **Step 1:** a short "String for iPhone" paragraph after the phone link's: `ios/` built by XcodeGen on GitHub's
  Mac (`ios.yml`: tests, screenshots, privacy check); `testflight.yml` (dry run on push, upload by hand and monthly
  from `main`, the secrets' names, cloud signing, `quiet.py` and why, the build number as run number: renaming the
  workflow restarts it, so raise `MARKETING_VERSION` then). Lines up to 120 characters.
- [ ] **Step 2: Commit and push** (`Describe the iPhone builds and TestFlight`).
