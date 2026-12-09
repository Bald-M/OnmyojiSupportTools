# Agent guidance

## Read first

- `CONTEXT.md` defines project terms; keep it conceptual.
- `docs/adr/` records durable architectural decisions.
- `docs/agents/decision-log.md` records decisions that are already settled. Read the entries touching your area and build on them instead of re-deriving them.
- `CONTRIBUTING.md` defines contribution, testing, PR, and changelog rules.

## Invariants

- Windows x64 is the only build and release target.
- This is a Tauri desktop application. Do not add an HTTP server or browser deployment path.
- Vue accesses devices only through the commands registered in `src-tauri/src/lib.rs`.
- `DeviceManager` owns ADB discovery, process execution, timeouts, config, device state, frames, and tap validation.
- Never invoke a shell for ADB. Pass the executable and every argument separately, with a timeout.
- Preserve one active device. Switching devices invalidates the frame and selected coordinates.
- Transfer screenshot bytes directly; do not add Base64 or re-encoding.
- Bundle only the pinned, checksum-verified open-source ADB declared in `src-tauri/adb-distribution.json`; never download ADB at application runtime, and preserve its license and notices.
- Keep the bundled ADB server isolated from external ADB consumers and stop only the server instance owned by this application.
- Do not copy OnmyojiAutoScript GPLv3 code, game assets, or templates.

## Decisions and gates

- A record-type ticket (label `type:record`) asks for a recorded finding, not a verdict. Record it, then proceed; it is not a precondition for implementation work.
- Settled decisions live in `docs/agents/decision-log.md`. Do not reopen the same question as a new decision ticket, and do not restate a settled decision as a blocker.
- When a decision's conclusion is "still undetermined", the outcome is: keep the user-facing statement accurate, keep the capability scoped to what is already recorded, and continue. "Undetermined" resolves the gate; it does not hold it open.
- Compliance wording (account terms, release notes) constrains `README.md` and `CHANGELOG.md` phrasing only. It never constrains implementation work. See `DECISION-0001`.

## Completion checks

Keep changes narrow and test observable behavior. Run `pnpm check` and `pnpm frontend:build`; run `pnpm build:windows:x64` on Windows. Build artifact names must contain version, platform, and architecture. Update user documentation and `CHANGELOG.md` when behavior changes.

## Agent skills

### Issue tracker

Use GitHub Issues for tickets and specs; read `docs/agents/issue-tracker.md` before tracker operations.

### Domain docs

Single-context layout; read `docs/agents/domain.md` when exploring project terms or architectural decisions.
