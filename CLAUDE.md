# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

Read `AGENTS.md` first: it holds the invariants (Windows x64 only, no HTTP server, no shell for ADB, one active device, raw screenshot bytes, pinned bundled ADB, no OnmyojiAutoScript code/assets) and the completion checks. `CONTEXT.md` defines domain terms (active device, screenshot frame, click target, final point, activity configuration, recognized state, activity session…); use them as defined. `docs/adr/` records the architectural decisions; `CONTRIBUTING.md` covers branches, commit types and changelog rules. Project docs, issues and PRs are written in Chinese.

## Commands

Toolchain: Node ≥ 22.12, pnpm 11.19, Rust stable.

```shell
pnpm install --frozen-lockfile
pnpm dev                 # prepare bundled ADB, then tauri dev
pnpm frontend:dev        # Vite only (no Tauri backend; invoke() calls will fail)
pnpm check               # full gate: prepare:adb, eslint, vue-tsc, node + vitest tests, cargo fmt --check, clippy -D warnings, cargo test
pnpm frontend:build      # vue-tsc + vite build
pnpm build:windows:x64   # NSIS installer into dist/ (on macOS cross-compiles via cargo-xwin; needs `brew install llvm nsis` and `cargo install --locked cargo-xwin`)
```

Single tests:

```shell
pnpm exec vitest run src/lib/coordinates.test.ts        # one frontend file
pnpm exec vitest run -t "name substring"                # by test name
cargo test --manifest-path src-tauri/Cargo.toml <name>  # Rust tests matching <name>
node --test scripts/build-windows.node-test.mjs         # build-dispatcher tests
```

`pnpm prepare:adb` (run by `dev` and `check`) fetches the pinned Platform-Tools archive from the URL in `src-tauri/adb-distribution.json` on first run, verifies SHA-256 and caches it; later runs reuse the cache. Rust tests that depend on Windows APIs are `cfg(target_os = "windows")`, so some coverage only runs in CI (`windows-2025`). CI also validates that PR titles are Conventional Commits.

## Architecture

Tauri 2 app: Vue 3 UI in `src/`, Rust backend in `src-tauri/src/`, connected only by IPC.

- `src-tauri/src/lib.rs` registers every `#[tauri::command]`; each is a thin wrapper over `DeviceManager`. `src/lib/device.ts` is the matching frontend wrapper around `invoke`, and `src/types/device.ts` mirrors the Rust serde types (Rust uses `rename_all = "camelCase"`). Adding a device capability means touching all three.
- `src-tauri/src/device.rs` holds `DeviceManager`, the single owner of ADB candidates/selection, the isolated bundled ADB server (port 5038), device list and active device, screenshot frames, tap validation with randomized delay/cancel, activity recognition and the activity session state machine (ADR-0004), and the preview session. Vue never decides actions: it polls `advance_activity` and renders the returned session.
- External effects sit behind traits injected into `DeviceManager` — `CommandRunner` (ADB processes with timeout), `AdbServerProbe`, `LocalEmulatorDiscovery`, `PreviewBackend`, `ActivityRuntime`. The test module at the bottom of `device.rs` provides fakes (`FakeRunner`, etc.); new behavior should be tested through these fakes rather than a real device.
- `activity.rs`: activity configuration (versioned, bound to frame size/orientation), irreversible 4×4 quantized color features, unique-winner recognition, realm raid task transitions. `click.rs`: random final-point sampling for point/rect targets. `emulator_discovery.rs`: MuMu 12 discovery via the Windows TCP listener table plus `MuMuManager.exe info -v all`. `preview.rs`: prototype `screenrecord` H.264 stream streamed over a Tauri `Channel`. `process.rs`: `background_command` builds every child process (adds `CREATE_NO_WINDOW` on Windows).
- Frontend: `src/App.vue` is the shell: a top bar (active device, task status, emergency stop), a left navigation and four views (运行 / 校准 / 调试 / 设置) built from the panels in `src/components/` (device toolbar, screenshot canvas with region editor, inspector, configuration management, calibration, task control, farming loop, ticket reading, ticket gauge calibration, pause-notification settings, diagnostics, status bar). The screenshot panel is shared by three views and must stay mounted (hidden with `v-show`), because the preview decoder draws to its canvas. The shell uses Tailwind CSS 4 and shadcn-vue components in `src/components/ui/` (ADR-0010); all panels use it, with Tailwind Preflight as the base reset. `src/styles.css` keeps only theme variables and, in the `components` layer, geometry and state styles that utilities express poorly (screenshot stage, selection handles and markers, calibration checklist, hint, summary and editor lists, the `spinning` animation). The generated `Input` and `NativeSelect` were changed to `defineModel` so the bound ref updates before other listeners on the element run; `Input` also rewrites the element when a parent listener corrects the value back to what it was. Shared state and handlers live in `src/composables/` (`useAppCore`, `useScreen`, `useActivityTask`, `useCalibration`, `usePreview`, `useDevice`); `appContext.ts` creates one instance of each per mounted App and provides it to the panels. `src/lib/coordinates.ts` maps letterboxed/scaled canvas positions to device pixels; `src/lib/h264.ts` decodes the preview stream with WebCodecs. Screenshots arrive as `ArrayBuffer` PNG bytes.
- Build: `scripts/build-windows.mjs` picks native MSVC or `cargo-xwin`, runs Tauri, checks the PE header, and leaves exactly one versioned installer in `dist/`. `scripts/prepare-bundled-adb.mjs` is the only way ADB resources get into the bundle.

## Docs to keep in sync

User-visible behavior changes update `README.md` and the `Unreleased` section of `CHANGELOG.md`; new terms go in `CONTEXT.md`; significant design trade-offs get a new ADR. Device-flow changes should be checked against `docs/windows-acceptance.md`.
