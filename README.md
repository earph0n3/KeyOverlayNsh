# KeyOverlay (NSH)

A Native Shell (NSH) port of [KeyOverlayRust](../KeyOverlayRust): the same
Windows key overlay for osu! and other rhythm games, with TOML presets and a
built-in settings window. The original project is left untouched.

The overlay and settings windows are declared with NSH (`nsh-core` 0.10.1):
the overlay is a `WindowKind::Overlay` window drawn on an NSH canvas each
display frame, and the settings window is built from NSH primitives and
controls. Keyboard and mouse input is captured system-wide through Windows
Raw Input (`RIDEV_INPUTSINK`) on a background message window, so taps shorter
than a display frame still count; `GetAsyncKeyState` polling is kept as a
fallback if Raw Input cannot be registered.

## Requirements

- Windows 10 1809+ or Windows 11.
- Rust 1.88+ with the MSVC toolchain, Visual Studio Build Tools ("Desktop
  development with C++") and the Windows SDK.
- Optional: the `nsh` CLI (`nsh 0.10.1`) for `nsh run`, `nsh check`,
  `nsh package` and `nsh test`. `cargo run` works without it.

## Run and check

```powershell
cargo run --locked
# or, with the NSH CLI:
nsh run
nsh check
cargo test --locked
```

Pass a preset file name as the first argument, as in the original:

```powershell
cargo run --locked -- mania.toml
```

Presets, background images, `hotkeys.toml`, `state.toml` and `themes.toml` live
in the writable data directory `%APPDATA%\KeyOverlay` (falling back to
`%LOCALAPPDATA%\KeyOverlay` or the executable's directory). On first run the
app creates `presets/default.toml` and `Resources/` there and copies any
legacy `presets/*.toml` / `Resources/` files from beside the executable.
Preset TOML files can be imported/exported from the settings window, and
background images can be imported into `Resources/`.

Default global hotkeys (editable in Settings → Global hotkeys, saved to
`hotkeys.toml`):

| Action | Shortcut |
|---|---|
| Open / close settings | `Ctrl+Alt+K` |
| Quit | `Ctrl+Alt+Q` |
| Show / hide overlay | `Ctrl+Alt+H` |
| Toggle click-through | `Ctrl+Alt+Shift+T` |
| Next preset | `Ctrl+Alt+N` |
| Reset counters | `Ctrl+Alt+R` |

The app is single-instance (`singleInstance` in `nsh.json` and
`AppOptions::single_instance`): launching it again activates the running
instance and opens settings. A tray icon offers settings, overlay visibility,
click-through, always-on-top, counter reset, preset switching and quit.
Clicking the overlay opens settings, and dragging the overlay moves it (when
click-through is off). The overlay's position and the last selected preset are
restored on the next launch.

## Capabilities

`nsh.json` declares the only capabilities the app uses:

```json
{
  "capabilities": {
    "application": true,
    "windows": {
      "kinds": ["normal", "overlay"],
      "levels": ["normal", "floating", "aboveDock"],
      "max": 12,
      "overlay": true
    }
  }
}
```

`application` grants the global shortcuts and `Quit`; `windows.overlay` is
required by NSH for the overlay window and for click-through
(`pointerEvents: "none"`). The same object is passed to `Root::capabilities_json`
in `src/main.rs` so `cargo run` enforces it too.

## What changed from the tiny-skia/winit version

- Rendering moved from `tiny-skia` + `softbuffer`/GDI to NSH's canvas
  (Direct2D on Windows). The scene order, colours, bars, counters, fading
  strips and background modes are preserved. The embedded Consolas face is
  shipped as an NSH asset; missing glyphs (CJK) use the system fallback.
- Opaque presets (`transparent_background = false`) open a normal flip-model
  opaque NSH window, avoiding DirectComposition alpha blending over a
  fullscreen game. Transparent presets open the NSH premultiplied-composition
  window; switching presets or toggling the setting opens the matching window
  because NSH cannot change `transparent` after a window opens. Transparent
  bar fading uses per-bar alpha/gradients instead of a per-frame
  `DestinationOut` offscreen composite. Capped animation ticks are driven by
  a high-resolution timer instead of `DwmFlush`, so a busy fullscreen game
  (for example osu! with the Optimal frame limiter) cannot throttle the
  overlay's `max_fps` cadence.
- The settings window uses a left navigation column (Layout, Keys, Appearance,
  Animation, Window, Hotkeys, Presets, Interface), a fixed top bar with the
  preset selector, Save / Revert / Save as, unsaved indicator and window
  actions, and a persistent live preview column. Pages contain unified card
  sections: sliders have numeric fields, colors have a HEX field with
  validation (`#RRGGBB` / `#RRGGBBAA`) beside the channel sliders, key rows
  support bind capture, display-name editing, reordering and removal, and the
  Presets page manages create/delete/import/export. Switching presets,
  reverting and closing with unsaved changes ask for confirmation.
- Built-in single-row layout templates (2K, 4K, 6K, 7K) can create a ready-to-use
  preset from the Presets page. Each key can override key/border/bar/font
  colors and counter visibility (`[key_styles.N]` in TOML); empty fields
  inherit the global style, and old presets keep working unchanged.
- Color themes: the Appearance page has built-in palettes (Default, Light,
  Dark, Esports high contrast) that only replace the six global color fields
  — keys, layout, window and animation settings stay untouched, and per-key
  overrides still take precedence. "Save current colors" stores a custom
  theme in `themes.toml` so it can be reused across presets; custom themes can
  also be applied or deleted. Applying a theme updates the live preview
  immediately and marks the preset dirty, and active palette matches are
  highlighted.
- Counters and stats: optional total presses and KPS overlay (`show_total`,
  `show_kps`, `stats_position`), plus cumulative counters kept across restarts
  (`counter_persistent`, saved per preset in `state.toml`). Reset counters
  clears both session and saved counts. Press animation (`press_scale`,
  `press_duration_ms`) scales pressed keys on press/release; Off/Subtle/Strong
  presets are in the Animation page. "Play test animation" runs a scripted
  tap-and-hold demo in the preview only, using the current bar speed, fading,
  press animation, KPS and counter settings without touching the overlay,
  real input or saved counters.
- The original KeyOverlay icon is embedded in the executable via `build.rs`
  (`assets/icon.ico`), used by `nsh.json` (`assets/icon.png`) for `nsh run` and
  packaging, and shown by the NSH windows and tray.
- Process auto-show: the Window page can show the overlay only while a
  configured foreground process is active (`auto_show_process`,
  `target_process`, e.g. `osu!.exe`; the `.exe` suffix and a full path are
  accepted). Foreground matching is polled on a 250 ms timer independent of
  display frames, so it still reacts when the overlay and settings windows
  are hidden. The manual show/hide master switch and hotkey remain in control:
  auto-show never overrides a disabled overlay.
- Preset management: the Presets page lists presets with the active marker and
  relative modification time, supports renaming and copying presets (saving
  unsaved edits first, preserving TOML comments), and keeps create/delete,
  import/export and layout-template actions.
- The Appearance page records the most recently used colors (up to 12, stored
  in `state.toml`) and shows them as clickable swatches for the selected color
  channel.
- External control API: when `control_enabled = true` (default port
  `17890`, `control_port`), a local HTTP server listens on `127.0.0.1` only.
  It exposes `GET /state`, `GET /`, and `POST /show`, `/hide`, `/toggle`,
  `/next-preset`, `/preset?name=<preset.toml>`, `/reset-counters`,
  `/click-through/toggle`, `/always-on-top/toggle`; mutations require POST
  and answers are JSON. This is intended for Stream Deck, OBS scripts or
  `curl`; enable it from the Window page.
- Background images in `Resources/` are read by Rust and passed to the canvas
  as `data:` URIs, so no filesystem capability is needed for them. The
  Background section lists every image with a thumbnail, file name and pixel
  dimensions; images can be imported, applied (or cleared with None) and
  deleted. Deleting the image currently used by the preset is refused, and
  the live preview follows the selected background mode (original, stretch,
  fill, fit, tile).
- Frame pacing: when `max_fps > 0` the tick loop wakes on a fixed
  high-resolution timer deadline (keeping phase across jitter, without catch-up
  bursts) and does not depend on display-frame callbacks or a `DwmFlush`
  ticker. `max_fps = 0` follows the display's frames instead; key polling still
  runs every tick.
- `vendor/nsh-platform-windows/` is a local copy of the Windows NSH backend
  with one fix: `gfx::Latency::wait` no longer blocks in
  `UnregisterWaitEx(INVALID_HANDLE_VALUE)` while a deferred frame wait is
  armed during a resize. That blocking call deadlocked against user32 locks
  and froze the settings window when dragging its border. See
  `vendor/nsh-platform-windows/PATCH.md` for the exact diff and the upgrade
  regression checklist.
- Presets remain TOML edited through `toml_edit`, so comments and unknown keys
  survive a save. Optional per-key overrides live under `[key_styles.N]` with
  `key_color`, `border_color`, `bar_color`, `font_color` and `counter`; empty
  or missing entries inherit globals. Stats and press-animation fields are
  optional too; older presets default to no stats and no animation.

## Layout

| File | Role |
|---|---|
| `src/lib.rs` | `App`, model state, tick loop, tray, single-instance handling, overlay and settings window declarations |
| `src/overlay.rs` | NSH canvas scene and preview rendering |
| `src/settings.rs` | Settings window UI, hotkey capture and preset actions |
| `src/config.rs` | TOML preset loading/saving, import/export, image import, key names and colour parsing |
| `src/input.rs` | Raw Input keyboard/mouse backend with polling fallback |
| `src/hotkeys.rs` | `hotkeys.toml` load/save, validation and conflict checks |
| `src/statefile.rs` | Saved overlay position and last preset |
| `src/preview.rs` | Scripted preview-test animation (isolated from real input/counters) |
| `src/process.rs` | Foreground process lookup and target-name matching for auto-show |
| `src/control.rs` | Localhost HTTP control API (state, visibility, presets, counters) |
| `src/themes.rs` | Built-in color themes and custom themes (`themes.toml`) |
| `src/appdir.rs` | Writable data directory and first-run migration |
| `src/filedialog.rs` | Native open/save file dialogs |
| `src/keys.rs`, `src/lang.rs`, `src/layout.rs`, `src/state.rs` | Ported from the original project |
| `build.rs` | Embeds `assets/icon.ico` into the Windows executable |
| `assets/consolab.ttf` | Embedded overlay/settings face |
| `assets/icon.ico`, `assets/icon.png` | Original project icon (executable, windows, tray, packaging) |
| `presets/default.toml` | First-run preset template |
| `vendor/nsh-platform-windows/` | Patched NSH Windows backend (resize deadlock fix; see `PATCH.md`) |

## License

GPL-3.0-or-later. See `LICENSE`.
