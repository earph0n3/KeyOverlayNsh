# Local patch: resize deadlock in `gfx::Latency`

Upstream: `nsh-platform-windows` 0.10.1 (crate renamed here as
`nsh-platform-windows-patched` so Cargo resolves the path dependency).

## Changed file

- `src/gfx.rs` only (all other files match upstream 0.10.1).

## Problem

While dragging a window border (interactive resize), the paint path called
`Latency::wait`, which cancelled a pending deferred frame wait with
`UnregisterWaitEx(wait, INVALID_HANDLE_VALUE)`. That blocks until the wait
callback returns, and the callback can need user32 locks held by the engine
thread while it is serving the window message. The settings window froze once
it was resized, and very large sizes made the freeze permanent.

## Fix

- `Latency::ready` and `Latency::wait` check `wait` / `wake.armed` first and
  report "not ready" while a deferred wait owns the next token; the deferred
  callback posts `WM_NSH_PAINT` when it completes.
- `Latency::reap` releases an already-fired wait with non-blocking
  `UnregisterWait` instead of `UnregisterWaitEx(..., INVALID_HANDLE_VALUE)`.
- `present` reaps the wait after a successful present instead of cancelling a
  live wait.

## Upgrade checklist

When updating `nsh-platform-windows`:

1. Compare the new upstream `src/gfx.rs` against this directory.
2. If upstream still blocks in `UnregisterWaitEx` during resize, reapply the
   `ready`/`wait`/`reap`/`present` changes or confirm upstream has an
   equivalent non-blocking fix, then remove this patch.
3. Rebuild with `cargo test --locked` and `cargo build --release --locked`.
4. Manual regression:
   - Open Settings and drag the right/bottom border continuously for several
     seconds; the window must repaint and never become unresponsive.
   - Resize to very large sizes (> 1600x1300 at 100% scale, and multiply by
     DPI if needed) and back; title bar drag and button hover must stay
     responsive.
   - Watch frame pacing during resize: overlay bars/animations should keep
     advancing without multi-second stalls (the deferred wait must post its
     paint instead of starving the loop).
   - Close the settings window with unsaved changes and confirm the modal
     still appears.
