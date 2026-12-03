# String for iPhone, step 1: pipeline and skeleton. Implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** An empty, always-dark String app for iPhone that GitHub's macOS runners build, test and screenshot on every
push, with no Mac and no Apple account.

**Architecture:** A SwiftUI app in `ios/`, described by an XcodeGen `project.yml` (the `.xcodeproj` is generated on
the runner, never committed). One GitHub Actions workflow on `macos-26` generates the project, runs the unit tests on
an iPhone simulator, then launches the app on chosen screens in dark and light system appearance and saves
screenshots as a workflow artifact. The work happens on the `iphone` branch in its own worktree.

**Tech Stack:** Swift 6, SwiftUI, XCTest, XcodeGen (Homebrew on the runner), GitHub Actions `macos-26`, `xcrun
simctl`, GitHub CLI (`gh`) on the PC to push, watch runs and download screenshots.

**Spec:** `docs/superpowers/specs/2026-12-03-string-iphone-design.md` (Milestone 1; Constraints; Builds and installs).

## Global Constraints

- Deployment target iOS 26.0; Swift 6; SwiftUI only.
- Target, scheme and product name `StringPhone` (a Swift module named `String` would shadow Swift's `String` type);
  the name on the home screen (`CFBundleDisplayName`) is `String`.
- Bundle id comes from `STRING_BUNDLE_ID` in `ios/Config/Base.xcconfig`, placeholder `app.string.phone.dev`; an
  optional, git-ignored `ios/Config/Local.xcconfig` (later made from secrets in CI) overrides it.
- No signing in step 1: `CODE_SIGN_IDENTITY = -`, `CODE_SIGN_STYLE = Manual`, empty `DEVELOPMENT_TEAM`. No secrets
  in the workflow.
- Always dark: `UIUserInterfaceStyle = Dark`, launch screen background `LaunchBackground` = rgb(5, 5, 6), root view
  `.preferredColorScheme(.dark)`. No white frame at any point.
- String's palette (`native/string-app/src/theme/themes.rs`, `STRING`), exactly: bg (5,5,6), bg2 (8,8,10), panel
  (11,11,13), panel2 (16,16,19), raised (22,22,26), ghost (58,58,65), deep (4,4,5), hair = white at alpha 18/255,
  hair2 = white at alpha 31/255, hair3 = white at alpha 56/255, text (233,233,236), secondary (201,201,207), muted
  (142,142,150), faint (90,90,98).
- Tints (`native/string-app/src/theme.rs`): Mono (236,238,242), Arc (120,220,255), Ember (255,190,112); setting
  `"arc"` → Arc, `"ember"` → Ember, anything else → Mono.
- App icon: `native/icon/logo.png` (1024×1024, RGB, no alpha) as-is. Credit line: `Logo by awepollyon`.
- Public repository: nothing personal in any file, commit or log (no names, user paths, hostnames, the person's other
  apps). Before every push, run the privacy scan in "Pushing" below.
- Work only on branch `iphone` in worktree `.worktrees/iphone`. Never push `main`. Commits use the repository's own
  identity and end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Free only: GitHub-hosted runners on this public repository. Workflow runs only on pushes to `iphone` and by hand.
- Screenshot artifacts hold only unsigned simulator output; retention 7 days.

## Review Focus

1. The phone is set to Light appearance: the launch screen and every screen must still be near-black. Pinned by the
   light-appearance and launch-moment screenshots in Task 3.
2. The runner image doesn't have the simulator model we name: the script must pick any available iPhone on an
   iOS 26-or-newer runtime instead of failing. Pinned by `pick-simulator.sh` in Task 1 (it never names a model).
3. The palette drifts from the PC's: pinned by `PaletteTests` in Task 2.
4. A push to `main` or a pull request from a fork starts a macOS run: triggers are `push` to `iphone` (paths `ios/**`
   and the workflow file) and `workflow_dispatch` only, with `permissions: contents: read`. Checked in Task 1, Step 6.
5. A launch argument that names no known screen shows a blank or crashed app: falls back to Home. Pinned by
   `ScreenRouteTests` in Task 1.

## Pushing (used by every task)

Every command in this plan runs from the repository root (the main checkout).

1. Privacy scan: every non-empty line of `%USERPROFILE%\.string-release\private-words.txt`, plus `$env:USERNAME`, is
   searched in every file that differs from `main`:
   ```powershell
   $words = @(Get-Content "$env:USERPROFILE\.string-release\private-words.txt" | Where-Object { $_.Trim() }) + $env:USERNAME
   git -C .worktrees/iphone diff main --name-only | ForEach-Object { Select-String -LiteralPath ".worktrees/iphone/$_" -Pattern $words -SimpleMatch -List } | ForEach-Object { $_.Path }
   ```
   Expected: no output. (Print only paths, never the matched words.)
2. `git -C .worktrees/iphone push -u origin iphone`
3. Find the run: `gh run list --branch iphone --workflow ios.yml --limit 1 --json databaseId,headSha` (its `headSha`
   must be the commit just pushed).
4. Watch it in the background (runs take several minutes): `gh run watch <id> --exit-status`.
5. On failure: `gh run view <id> --log-failed`.

Each CI run takes about ten minutes, so a task writes its tests and code together and pushes once, instead of pushing a
failing test first; a red run is still read and fixed before the task is done.

---

### Task 1: Work branch, project skeleton and the CI build

**Files:**
- Create: `ios/project.yml`, `ios/Config/Base.xcconfig`
- Create: `ios/String/App/StringPhoneApp.swift`, `ios/String/App/ScreenRoute.swift`
- Create: `ios/StringTests/ScreenRouteTests.swift`
- Create: `ios/ci/pick-simulator.sh`
- Create: `.github/workflows/ios.yml`
- Modify: `.gitignore` (add `ios/*.xcodeproj/`, `ios/Config/Local.xcconfig`, `ios/build/`)
- Move: `docs/superpowers/` (untracked in the main checkout) into the worktree, committed on `iphone`

**Interfaces:**
- Produces: `enum ScreenRoute: String, CaseIterable { case home, about }` with
  `static func from(arguments: [String]) -> ScreenRoute`, reading the value after `-screen`.
- Produces: `ios/ci/pick-simulator.sh` prints one simulator UDID on stdout, exit 0; exit 1 with a message on stderr if
  none.
- Produces: workflow `ios.yml`, job `build`, which later tasks extend.

- [ ] **Step 1: Make the worktree and move the design in**

```powershell
git worktree add .worktrees/iphone -b iphone main
Move-Item docs .worktrees/iphone/docs
```
Expected: `.worktrees/iphone` on branch `iphone`; `git status --short` in the main checkout shows nothing.

- [ ] **Step 2: Write `ScreenRouteTests`**

```swift
@testable import StringPhone
import XCTest

final class ScreenRouteTests: XCTestCase {
    func test_routeFromLaunchArguments() {
        XCTAssertEqual(ScreenRoute.from(arguments: ["app"]), .home)
        XCTAssertEqual(ScreenRoute.from(arguments: ["app", "-screen", "about"]), .about)
        XCTAssertEqual(ScreenRoute.from(arguments: ["app", "-screen", "nope"]), .home)
        XCTAssertEqual(ScreenRoute.from(arguments: ["app", "-screen"]), .home)
    }
}
```

- [ ] **Step 3: Write the project**

- `ios/project.yml`: project `StringPhone`, `deploymentTarget: {iOS: "26.0"}`, config files from
  `Config/Base.xcconfig`. Targets `StringPhone` (application, sources `String`, `info.path: String/Info.plist` with
  `CFBundleDisplayName: String`, `UIUserInterfaceStyle: Dark`, `UILaunchScreen: {UIColorName: LaunchBackground}`,
  `UISupportedInterfaceOrientations: [UIInterfaceOrientationPortrait]`) and `StringPhoneTests` (bundle.unit-test,
  sources `StringTests`, depends on `StringPhone`). Scheme `StringPhone` that tests `StringPhoneTests`.
- `ios/Config/Base.xcconfig`: `SWIFT_VERSION = 6.0`, `MARKETING_VERSION = 0.1.0`, `CURRENT_PROJECT_VERSION = 1`,
  `STRING_BUNDLE_ID = app.string.phone.dev`, `PRODUCT_BUNDLE_IDENTIFIER = $(STRING_BUNDLE_ID)`, the signing values
  from Global Constraints, then `#include? "Local.xcconfig"`.
- `StringPhoneApp.swift`: `@main struct StringPhoneApp: App`; its window shows `Color.black` filling the screen,
  `.preferredColorScheme(.dark)` (Task 2 replaces the body with the real Home).
- `ScreenRoute.swift`: the enum from Interfaces.
- `.gitignore`: the three lines from Files.

- [ ] **Step 4: Write `ios/ci/pick-simulator.sh`**

Bash, `set -euo pipefail`. From `xcrun simctl list devices available -j`, using `jq`: take runtimes whose key
contains `iOS-2` and whose major version is 26 or more, newest first; inside those, the first device whose name starts
with `iPhone`; print its `udid`. It names no model. If none, print `no iPhone simulator on iOS 26 or newer` to stderr
and exit 1. Mark it executable in git: `git update-index --chmod=+x ios/ci/pick-simulator.sh`.

- [ ] **Step 5: Write `.github/workflows/ios.yml`**

```yaml
name: iPhone
on:
  push:
    branches: [iphone]
    paths: ['ios/**', '.github/workflows/ios.yml']
  workflow_dispatch:
permissions:
  contents: read
concurrency:
  group: ios-${{ github.ref }}
  cancel-in-progress: true
jobs:
  build:
    runs-on: macos-26
    timeout-minutes: 40
    steps:
      - uses: actions/checkout@v4
      - run: xcodebuild -version
      - run: brew install xcodegen
      - run: xcodegen generate
        working-directory: ios
      - id: sim
        run: echo "udid=$(ios/ci/pick-simulator.sh)" >> "$GITHUB_OUTPUT"
      - run: >
          xcodebuild test -project ios/StringPhone.xcodeproj -scheme StringPhone
          -destination "id=${{ steps.sim.outputs.udid }}" -derivedDataPath ios/build -quiet
```

- [ ] **Step 6: Check the triggers**

Read the workflow back: `on:` has only `push` (branch `iphone`, the two paths) and `workflow_dispatch`; no `schedule`,
no `pull_request`, no `secrets.` anywhere. Expected: true.

- [ ] **Step 7: Commit and push**

```powershell
git -C .worktrees/iphone add .gitignore .github ios docs
git -C .worktrees/iphone commit -m "Start String for iPhone: project skeleton and a build on GitHub's Macs"
```
Then "Pushing" above. Expected: the run passes; its log shows `xcodebuild -version` with Xcode 26 or newer and
`Executed 1 test, with 0 failures`.

---

### Task 2: String's palette, tints and the dark Home placeholder

**Files:**
- Create: `ios/String/Theme/Palette.swift`, `ios/String/Theme/Tint.swift`
- Create: `ios/String/Screens/HomePlaceholder.swift`
- Create: `ios/String/Resources/Assets.xcassets/Contents.json`,
  `.../LaunchBackground.colorset/Contents.json` (sRGB 5, 5, 6, alpha 1, one appearance-agnostic entry)
- Modify: `ios/String/App/StringPhoneApp.swift` (show `HomePlaceholder`)
- Modify: `ios/project.yml` (resources `String/Resources`)
- Test: `ios/StringTests/PaletteTests.swift`, `ios/StringTests/TintTests.swift`

**Interfaces:**
- Consumes: `ScreenRoute` (Task 1).
- Produces: `struct RGBA: Equatable { let r, g, b: UInt8; let a: UInt8; var color: Color }` with
  `init(_ r: UInt8, _ g: UInt8, _ b: UInt8, a: UInt8 = 255)` (unpremultiplied).
- Produces: `enum Palette` with `static let` values named exactly as the PC: `bg, bg2, panel, panel2, raised, ghost,
  deep, hair, hair2, hair3, text, secondary, muted, faint` (all `RGBA`).
- Produces: `enum Tint: Equatable { case mono, arc, ember }` with `init(setting: String?)` and `var rgba: RGBA`.
- Produces: `struct HomePlaceholder: View` (`tint: Tint`, default `.mono`).

- [ ] **Step 1: Write `PaletteTests.test_stringPaletteMatchesPC` and `TintTests.test_tintFromSetting`**

`PaletteTests` asserts all fourteen values from Global Constraints, e.g.
`XCTAssertEqual(Palette.bg, RGBA(5, 5, 6))`, `XCTAssertEqual(Palette.hair, RGBA(255, 255, 255, a: 18))`,
`XCTAssertEqual(Palette.hair3, RGBA(255, 255, 255, a: 56))`, `XCTAssertEqual(Palette.faint, RGBA(90, 90, 98))`.
`TintTests` asserts `Tint(setting: nil) == .mono`, `Tint(setting: "arc") == .arc`, `Tint(setting: "ember") == .ember`,
`Tint(setting: "forest") == .mono`, and `Tint.arc.rgba == RGBA(120, 220, 255)` (and the other two).

- [ ] **Step 2: Implement `Palette`, `Tint`, `RGBA`**

`RGBA.color` is `Color(.sRGB, red: Double(r)/255, green: …, blue: …, opacity: Double(a)/255)`.

- [ ] **Step 3: Implement `HomePlaceholder`**

Fills the screen with `Palette.bg` (ignoring safe areas). Centered: the word `String` in `Palette.text`, system font,
34 pt, semibold; under it, `Nothing here yet.` in `Palette.muted`, 15 pt; a 1 pt line in `Palette.hair2` between
them, 120 pt wide, with a 2 pt dot at its centre in the tint colour. The app's window shows it for `.home`.

- [ ] **Step 4: Commit and push**

Commit message: `iPhone: String's palette, tints and a dark home screen`. Then "Pushing". Expected: run passes,
`Executed 3 tests, with 0 failures`.

---

### Task 3: About screen, icon, and screenshots of every screen in dark and light appearance

**Files:**
- Create: `ios/String/Screens/AboutScreen.swift`
- Create: `.../Assets.xcassets/AppIcon.appiconset/` (`Contents.json`: one universal iOS 1024×1024 entry, file
  `logo.png` copied from `native/icon/logo.png`), `.../Logo.imageset/` (same picture, for the About screen)
- Create: `ios/ci/screenshots.sh`
- Modify: `ios/String/App/StringPhoneApp.swift` (route `.about` → `AboutScreen`)
- Modify: `ios/project.yml` (`ASSETCATALOG_COMPILER_APPICON_NAME: AppIcon`)
- Modify: `.github/workflows/ios.yml` (screenshot and upload steps)

**Interfaces:**
- Consumes: `ScreenRoute`, `Palette`, `Tint` (Tasks 1–2); `pick-simulator.sh`'s UDID (Task 1, step output
  `steps.sim.outputs.udid`).
- Produces: artifact `screenshots` holding `dark-home.png`, `dark-about.png`, `light-home.png`, `light-about.png`,
  `light-launch.png`.

- [ ] **Step 1: Implement `AboutScreen`**

On `Palette.bg`: the logo (`Logo`, 96 pt, 18 pt corner radius), `String` in `Palette.text`, the line
`Version <CFBundleShortVersionString> (<CFBundleVersion>)` in `Palette.muted`, and `Logo by awepollyon` in
`Palette.faint`.

- [ ] **Step 2: Write `ios/ci/screenshots.sh <app> <out-dir> <udid>`**

Bash, `set -euo pipefail`. Boot the UDID (`xcrun simctl bootstatus <udid> -b`), install the app, read its bundle id
with `/usr/libexec/PlistBuddy -c 'Print CFBundleIdentifier' <app>/Info.plist`. For each appearance in `dark light`:
`xcrun simctl ui <udid> appearance <a>`; for each screen in `home about`: `xcrun simctl launch --terminate-running-process
<udid> <bundle> -screen <s>`, `sleep 3`, `xcrun simctl io <udid> screenshot <out>/<a>-<s>.png`. Last, in light
appearance: terminate the app, launch it, `sleep 0.3`, screenshot `<out>/light-launch.png` (the launch screen moment).
Mark it executable as in Task 1.

- [ ] **Step 3: Add the workflow steps after the tests**

```yaml
      - run: >
          ios/ci/screenshots.sh ios/build/Build/Products/Debug-iphonesimulator/StringPhone.app
          ios/build/screenshots "${{ steps.sim.outputs.udid }}"
      - uses: actions/upload-artifact@v4
        with:
          name: screenshots
          path: ios/build/screenshots
          retention-days: 7
```

- [ ] **Step 4: Commit and push**

Commit message: `iPhone: About screen, String's icon, and screenshots on every build`. Then "Pushing". Expected:
run passes and has an artifact named `screenshots`.

- [ ] **Step 5: Look at the screenshots**

```powershell
gh run download <id> --name screenshots --dir test-runs/iphone-shots/<id>
```
Open all five. Expected: every one is near-black (no white or light area, including `light-launch.png` and both
`light-*` screens), `String` and the tint dot are visible on Home, the logo and credit on About. Then send them to the
person.
