# AliasForge: Electron → Rust (Tauri 2) migration plan

Status: PLAN ONLY. No code changed. Needs Ramesh's go-ahead before Phase 1.

## 1. Approach

**Tauri 2** (Rust core + system webview), not a full native-UI rewrite.

Why:
- The UI (`src/renderer/index.html`, `static/js/*` ~2.9k lines, `static/css/*` themes) is plain HTML/CSS/JS and carries over almost unchanged.
- Only the main process (`main.js` 655, `tray.js` 307, `updater.js` 1314, `preload.js` 102) is rewritten in Rust.
- `cargo` 1.92 and `cargo-tauri` 2.9.6 are already installed.
- Bundle drops from ~100 MB+ to roughly 10 MB. Mac/Win/Linux targets stay.

Rejected: egui/iced/Slint (rewrites the whole UI and the VS Code-style themes, big risk for no user gain).

## 2. What gets ported (inventory)

| Electron piece | Rust/Tauri replacement |
|---|---|
| `ipcMain.handle` channels: `system:get-platform`, `settings:load/save`, `aliases:load/save/import/export`, `shell:detect`, `file:read/write/backup`, `updater:check`, `app:getLogPath`, `open-folder` | `#[tauri::command]` fns in `src-tauri/src/commands/*.rs`, same names and same JSON shapes (`{success, ...}`) |
| `preload.js` (`contextBridge`, `invokeSecure`) | Thin `static/js/bridge.js` exposing the same `window.api.*` over `@tauri-apps/api` `invoke`. Renderer code stays untouched |
| `writeAliasesToShell`, `parseAliasesFromShell`, `getShellConfigPath`, `validateFilePath` | `shell_config.rs` (pure functions, easy to unit test) |
| `tray.js` | `tauri::tray` (TrayIconBuilder + menu) |
| `updater.js` + `electron-updater` | `tauri-plugin-updater` (GitHub releases, signed `latest.json`). The 1314-line custom flow is cut down to what the UI actually calls |
| `electron-log` | `tauri-plugin-log` (file in app log dir; `app:getLogPath` keeps working) |
| `electron-builder` config | `tauri.conf.json` bundle: dmg/app (x64+arm64), nsis/msi (x64), AppImage/deb (x64) |
| Jest tests | `cargo test` (Rust units) + kept Jest tests for renderer JS |
| `pug` dependency | Check if used. If not, drop it |

## 3. Safety rules for the shell-config code (non-negotiable)

These are the contract the Rust port must keep, each backed by a test:
1. Always back up the shell config before writing (`<file>.aliasforge-backup-<ts>`).
2. Only touch text between `# >>> AliasForge managed aliases >>>` and `# <<< AliasForge managed aliases <<<`. Everything outside is byte-for-byte unchanged (including CRLF, no trailing newline, non-UTF8-safe handling).
3. Write atomically (temp file in the same dir, then rename) so a crash never leaves a half-written rc file.
4. Rollback restores the latest backup; backup retention (`backupCount: 5`) is preserved.
5. `validateFilePath` keeps its allow-list behaviour. Rust adds canonicalisation to defeat `..` and symlink escapes.
6. Existing `aliases.json`/settings from the Electron app must load unchanged (same location, same schema). Users must not lose data on upgrade.

## 4. Phases

**Phase 0 – Baseline (before touching anything)**
- Branch `rust-migration` off `main`. Note: working tree has an unstaged `package-lock.json` change and untracked `.github`. Decide to keep/stash first.
- Run `npm test`; record pass/fail and coverage as the baseline.
- Snapshot golden fixtures from the current app: sample `.zshrc`/`.bashrc`/fish/PowerShell profiles in → expected managed-block out; sample `aliases.json` and settings.json.
- Record the real userData path and file names used today so Tauri uses the same ones.

**Phase 1 – Scaffold**
- `src-tauri/` with Tauri 2, `frontendDist` pointed at the existing static files (move `src/renderer/index.html` to `ui/` or set the path in config), CSP set, capabilities limited to the commands we define (no broad fs/shell plugin permissions).
- App window opens with the current UI; commands stubbed.

**Phase 2 – Core commands (Rust)**
- Port in this order: platform/settings/aliases load+save → shell detect → file read/write/backup → import (parse) → export (managed block) → rollback → open-folder → log path.
- Each command ships with its unit tests and golden-fixture tests from Phase 0.
- Add `bridge.js` so the renderer calls `window.api.*` exactly as before.

**Phase 3 – Tray, updater, logging**
- Tray menu parity with `tray.js`.
- Updater via plugin; generate updater signing key (Ramesh holds the private key, not committed). Verify against a draft release only.
- Logging plugin wired; log path command returns it.

**Phase 4 – Packaging and CI**
- `tauri build` for mac (arm64 + x64), win, linux. Update `release.sh` to bump `tauri.conf.json` + `Cargo.toml` + `package.json` together.
- Replace the electron-builder publish scripts. Signing/notarisation stays as it is today (mac `sign: false`) unless Ramesh says otherwise.
- Do NOT push, tag or release; all dry-run local builds only.

**Phase 4a – Bridge release 1.0.2 (see section 4a)**: build and test first; releasing it comes before the Rust release.

**Phase 5 – Test (see section 5)**

**Phase 6 – Clean up (see section 6), only after Phase 5 is green**

## 4a. Bridge release (Electron 1.0.2), shipped BEFORE the Rust release

Goal: every user who updates to 1.0.2 is forced to download the Rust app as soon as it is published. Electron's updater cannot install a Tauri build over itself (different app and artifacts), so 1.0.2 sends users to the new download instead.

Order of events (each release step needs Ramesh's explicit go-ahead):
1. Build and test 1.0.2 (Electron, small change, `npm test` green).
2. Ramesh releases 1.0.2. Existing 1.0.1 users get it through the normal updater prompt.
3. No waiting period (decided by Ramesh): the Rust app is the immediate next release after 1.0.2. Finish and fully test the Rust app first; 1.0.2 is released only when 2.0.0 is ready to follow straight away.
4. Ramesh releases the Rust app (2.0.0).
5. From then on, any 1.0.2 launch detects it and shows the forced screen.

What 1.0.2 changes (small, in `updater.js` / `main.js` / renderer):
- On startup and on each existing update check, call the GitHub releases API for `rrajendran/alias-forge` directly (not electron-updater, because a Tauri release has no `latest.yml` and would make electron-updater error).
- "Rust app available" = latest release tag major >= 2 (or the release has a `migration: rust` marker in its notes/asset name). Pick one rule and write it down.
- If available: show a blocking full-window "AliasForge has moved to a new app" screen. It lists the platform-matched download link, opens it in the browser, and has no close or continue button other than Quit. Main UI stays locked behind it.
- Before the lock, the screen offers "Export my aliases backup" so users can never be stuck without their data. The Rust app reads the same data files (section 3, rule 6).
- If the API call fails (offline, rate-limited, API changed): fail open. The app works normally; never lock users out because of a network error.
- Cache the last positive result locally so the lock still holds offline once seen.
- 1.0.2 does no other behaviour changes. Tests: mock the API (not available / available / error / offline-after-seen), check the lock UI, check platform-to-asset mapping.

Test the bridge before releasing: point it at a draft or test repo or a local mock server, run it on macOS/Windows/Linux, confirm unlocked when no Rust release exists and locked when one does.

### Older releases (1.0.0, 1.0.1 and earlier): push them to 1.0.2

Already-installed old builds cannot be changed. Their updater shows "Download Now / Later" on startup and every 6 hours, so we cannot make that mandatory. What we can do, and will:
- Release 1.0.2 as the GitHub "latest" release with a valid `latest*.yml` for mac, win and linux, so every old build's updater finds it and prompts at each launch and every 6 hours.
- Make 1.0.2's release notes explicit: "Required update. The next release is a new app."
- Keep the 1.0.2 update dialog text strong and platform-correct.
- Keep the old 1.0.0/1.0.1 release assets in place (deleting them breaks nothing for installed apps and gains nothing).
- After 2.0.0 ships, the "latest" release is a Tauri release with no `latest*.yml`, so old builds that never got 1.0.2 can no longer self-update at all. That is why 1.0.2 must be live and the "latest" release for a stretch before 2.0.0, even if short. This is the one place a gap exists: a user who ignores the prompt stays on the old build until they reinstall by hand.
- Optional hardening (needs Ramesh's call): keep a pinned release note and the README download link pointing to the latest app, so manual visitors land on the right build.

Limits (be upfront):
- Users on 1.0.1 or older can only be prompted, not forced, to reach 1.0.2 (see above). Once they take 1.0.2, the lock applies. Those who never accept the prompt cannot be forced.
- Users who skip 1.0.2 and later install 2.0.0 fresh are fine.
- "Forced" is enforced inside the old app only; it does not delete or disable anything on disk.

## 5. Test plan

Automated:
- `cargo test`: managed-block insert/replace/remove, content outside block untouched, CRLF/no-trailing-newline/empty file/missing file, backup created before write, atomic write, rollback, retention of 5 backups, path validation (`..`, symlink, outside home), per-shell syntax (zsh/bash/fish/PowerShell/cmd), import parser on real-world rc fixtures (quotes, `=` in values, comments, functions).
- Round-trip test: import → export → import gives the same aliases.
- Backward-compat test: load an Electron-era `aliases.json` and settings.json.
- `cargo clippy -D warnings` and `cargo fmt --check`.
- Renderer: keep Jest for `static/js` (bridge mocked).

Manual (on a throwaway HOME, never Ramesh's real rc files):
- Launch with `HOME=/tmp/af-home`; for each shell: import, add/edit/disable/bulk-delete, export, open a new shell and confirm the alias works, rollback, confirm rc file outside the block is identical (`diff`).
- Themes (dark/light/sunset/forest) and OS theme follow; command palette; tags/profiles/search.
- Tray: open/quit/menu items. Updater: check against a draft release. Log file appears.
- Upgrade test: install Electron 1.0.1, create data, install Tauri build, data intact.
- Platform pass: macOS arm64 + x64 (Rosetta), Windows 10/11, Ubuntu (AppImage + deb). Windows/Linux need a VM or CI runner.
- Size/startup comparison vs Electron build (report numbers).

Exit criteria: all automated green, manual checklist done on all three OSes, zero diffs outside managed blocks.

## 6. Clean-up after migration

Only after Phase 5 passes and Ramesh approves:
- Delete: `src/main/*`, `src/preload/*`, `tests/main.test.js` (replaced), `package-lock.json`, `node_modules`, `coverage/`, `dist/`.
- `package.json`: remove `electron`, `electron-builder`, `electron-log`, `electron-updater`, `pug` (if unused), the `build` block, `postinstall`, `publish:*`/`build:*` scripts. Keep a minimal one (or drop it) for Jest + `tauri` scripts.
- Remove electron-specific files: `assets/entitlements.mac.plist` (re-create under `src-tauri` only if still needed), unused icon variants after `cargo tauri icon` regenerates them; fold `generate-icons.sh` into that command.
- Update `release.sh`, `.gitignore` (`target/`, `src-tauri/gen`), README, `alias-forge.instructions.md` (tech stack line says Electron/Pug), `releaseNote.md`.
- `.github` contains unrelated Java/Python/SQL prompts; review and prune what doesn't apply (needs Ramesh's call, it's untracked).
- Keep a git tag/branch of the last Electron version for rollback of the migration itself (tag only with Ramesh's go-ahead).
- Final: fresh clone → `cargo test` + `cargo tauri build` works from README steps alone.

## 7. Risks

- **Updater continuity**: solved by the 1.0.2 bridge release (section 4a). Risk: the lock must fail open, or a GitHub outage could block users. 1.0.2 goes out immediately before 2.0.0 with no adoption wait, so fewer users will be on 1.0.2 when the lock starts; anyone still on 1.0.1 won't be forced.
- **Webview differences**: WKWebView/WebView2/WebKitGTK render slightly differently from Chromium. Check CSS themes on all three.
- **Windows `ia32`** is dropped (Tauri 2 supports x64/arm64). Confirm that's acceptable.
- **Signing/notarisation** not set up today; unchanged scope.
- **Effort estimate**: about 5–8 working days for Phases 0–4, plus 2–3 for cross-OS testing and clean-up.

## 8. Decisions needed from Ramesh

1. Go-ahead for Tauri 2 as the approach.
2. OK to drop Windows ia32?
3. Keep or prune the untracked `.github` folder, and what to do with the unstaged `package-lock.json` change.
4. Bridge release 1.0.2: confirm the forced-download design (blocking screen with backup export, fail open offline).
5. Rule for "Rust app available" (tag major >= 2 is my suggestion).

## 9. Build status (2026-12-29)

Built locally, nothing committed, pushed, tagged or released.

- Branch `rust-migration` (working tree): Tauri 2 app in `src-tauri/`, UI in `ui/`, Electron files removed, README/instructions/release.sh updated. `cargo test` 27 pass, `cargo clippy -D warnings` and `cargo fmt --check` clean. macOS release app 15 MB.
- Branch `bridge-1.0.2` (worktree `.bridge-worktree/`, uncommitted): Electron 1.0.2 migration gate (`src/main/migration.js`, hook in `main.js`, wording in `updater.js`), 19 Jest tests pass (10 new). Lock dialog not run end to end (Electron binary not installed in the worktree).
- Deviation from the plan: update check uses the GitHub releases API and opens the download page, instead of the in-place signed updater. The signed updater needs a signing key that only Ramesh should hold.
- Not yet done: Windows and Linux builds/tests, upgrade test from an installed Electron build, tray manual test.

## 10. Release plan for 2.0.0 (drafted 2026-12-29, nothing executed)

Order matters: the moment 2.0.0 is published as "latest", every installed Electron 1.0.2 shows the blocking dialog, so every platform's installer must already be attached.

**Gate 0 - decisions needed from Ramesh**
1. Go-ahead to commit on `rust-migration`, merge to `main`, push, tag `v2.0.0`, publish.
2. Windows and Linux: no CI exists. Either add a GitHub Actions matrix (macOS, Windows, Ubuntu) or build on each OS by hand. Publishing without them would lock those users out with nothing to download.
3. Electron 1.0.3 patch with the disable fix (optional; must ship before 2.0.0).
4. Keep or prune the untracked `.github/` prompts folder; confirm dropping Windows ia32.

**Step 1 - Fix `release.sh` (it is unsafe as written)**
- It publishes the GitHub release before any installer exists. Change to: create as draft, upload all assets, then publish.
- It pushes `main` while the work is on `rust-migration`: release from `main` after merge, and refuse to run on any other branch.
- Commit message says "Clyp Release"; change to "AliasForge Release - v<version>". No AI attribution lines.
- Do not delete and re-create an existing tag or release without asking.

**Step 2 - Pre-release checks (on the release commit)**
- `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check` all clean.
- Version in sync across `package.json`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json` (2.0.0).
- Update `releaseNote.md` (still describes v0.0.1) and this plan's section 9.
- Manual pass on a built release app per OS: launch (splash closes, Dock/taskbar icon), shell picker, import, Save to Shell on a throwaway HOME (backup made, bytes outside block identical, rollback works), enable/disable, tray, update check.
- Upgrade test: install Electron 1.0.2, confirm data in `~/Library/Application Support/AliasForge/data` loads unchanged in 2.0.0, then run the 1.0.2 lock dialog against a mock "latest = v2.0.0".
- Real `~/.zshrc` is never used for tests.

**Step 3 - Build installers**
- macOS: dmg (arm64 and x64, or universal). Windows: NSIS setup. Linux: AppImage and deb.
- Name assets predictably so the 1.0.2 gate's Download button lands on the right page.
- Code signing and notarisation are separate: unsigned macOS and Windows builds trigger Gatekeeper and SmartScreen warnings. Ramesh holds any keys.

**Step 4 - Draft release**
- Tag `v2.0.0` on `main`, create a DRAFT release with notes (migration message, data is kept, how to back up, known limits), attach every installer.
- Download each asset from the draft and check size, and open the macOS one.

**Step 5 - Publish (needs explicit go)**
- Publish as latest. Check `releases/latest` returns v2.0.0 and is not draft or prerelease (the 1.0.2 gate requires that).
- Smoke test: a machine with 1.0.2 shows the lock dialog and Download opens the new page.

**Step 6 - Roll back plan**
- If a blocker appears: unpublish (back to draft) or mark prerelease. The 1.0.2 gate fails open, so users are released again. Fix forward as 2.0.1.

**Step 7 - Clean up after release**
- Delete branch `bridge-1.0.2` and `.bridge-worktree/` once 1.0.2 is no longer needed, drop old Electron references from docs, and record the release in memory.
