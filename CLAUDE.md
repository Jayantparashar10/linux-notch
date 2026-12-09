# Linux Notch

A hover-to-open notch under the GNOME clock: media with artwork colours, system stats, calendar, Docker, and a glow showing Claude Code / Codex status. A Rust service (`notchd`) owns all data and logic. A small GNOME Shell extension only draws the UI and sends clicks back. They talk over the D-Bus session bus.

The full design, phases and "done when" lists are in `plan.md`. Work one phase at a time and do not start a phase until the previous one's "done when" boxes are all ticked.

## Project rules

- Target GNOME Shell 50 and Ubuntu 26.04 only (Wayland only). Use ES module imports.
- Never import Gtk, Gdk or Adw in the extension. Create nothing at import time; create everything in `enable()` and destroy everything in `disable()`.
- No business logic in JavaScript. If a feature needs a decision, it belongs in notchd.
- The D-Bus contract in `notch-core` is the single source of truth. Change it first, then both sides.
- Keep the extension small and plain: no unused code, no comments addressed to an AI. The user will review every line by hand before publishing to extensions.gnome.org.
- Rust: `cargo fmt`, `cargo clippy -- -D warnings` and `cargo test` must pass before a phase is done.
- Parse agent hooks defensively: read only `hook_event_name`, `session_id`, `cwd`, `notification_type`, and for PermissionRequest `tool_name` and `tool_input` (`command`, `file_path`, `description`); ignore unknown fields and events.
- Never test a new extension build in the real session. On Wayland a shell crash logs the user out. Start the nested session with `dev/devkit.sh` (never plain `dbus-run-session gnome-shell --devkit`, which shares the real dconf database), then run commands against it after `. "$XDG_RUNTIME_DIR/notch-devkit.env"`. Never set only `DBUS_SESSION_BUS_ADDRESS`: without `DCONF_PROFILE`, writes land in the real settings. Stop it by killing the nested `gnome-shell`, not `dbus-run-session`.
- Do not commit the Netflix logo or any other trademarked artwork.
- Extension changes need a nested shell restart (modules are cached). Check them with `gjs -m dev/nested-input.js unsafe` and `gjs -m dev/nested-input.js hovertest N` (after sourcing the env file); `org.gnome.Shell.Eval` then works on the nested bus for counting actors and handlers. GTK apps inside the nested shell need `GSK_RENDERER=cairo WAYLAND_DISPLAY=wayland-1`.
- Media testing: `NOTCHD_MEDIA_BUS=unix:path=/run/user/1000/bus` makes a notchd on the nested bus follow the real session's players (Ardia). Without it, `gjs -m dev/fake-player.js "title|artist|artUrl" ...` provides a scripted player on the nested bus. Snap players (VLC, Spotify, Firefox) answer only unconfined callers; Claude's shell has an AppArmor label, so test them through the systemd notchd, not a notchd started from the shell.
- Agent testing without touching the user's config: `claude -p ... --settings <file with hooks>` and `codex exec --dangerously-bypass-hook-trust` with `CODEX_HOME` set to a temp folder (symlink `auth.json`). Hook commands can target the devkit notchd with `env DBUS_SESSION_BUS_ADDRESS=... notchctl hook <source>`. Replaying `tests/fixtures/hooks/*.jsonl` lines through `notchctl hook` reproduces real sessions.
- GNOME 50's `addChrome`/`addTopChrome` accept only `trackFullscreen` and `affectsStruts`; input goes to reactive actors, so there is no `affectsInputRegion`.
- The real session runs the installed package (since 2026-12-09): `linux-notch` 0.1.0 from `dist/` gives `/usr/bin/notchd`, `/usr/bin/notchctl` and `/usr/lib/systemd/user/notchd.service` (enabled). There are no `cargo install` copies. To update it: `packaging/build-deb.sh`, then the user runs `sudo apt install /home/jayant-parashar/gsoc/linux_notch/dist/linux-notch_<version>_amd64.deb` (needs the full path), then `systemctl --user restart notchd`. For development, run `target/debug/notchd` on the nested bus instead.
- The extension is installed in the real session as a copy from the zip (`gnome-extensions install --force`), not a symlink. That folder, `~/.local/share/gnome-shell/extensions/notch@jayantparashar10.github.io`, is also what the nested shell loads; the real shell reads it only at login. To test new code, put it there and test in the nested shell; before the user next logs in, the folder must hold a version that passed. Remove a symlink there with `rm` before `gnome-extensions install --force`, which deletes what it replaces.
- Releases and updates: `notch_core::CONTRACT` and `CONTRACT` in `dbus.js` must be raised together whenever a JSON shape or D-Bus method changes. `packaging/release.sh` builds and signs `dist/linux-notch-x86_64-linux.tar.gz`; only the user signs (the secret key is `~/.minisign/minisign.key` and never enters the repo). `notchctl update` and `install` refuse anything not signed with the key in `minisign.pub`. The test release in `tests/fixtures/release/` is signed with a throwaway test key whose secret was deleted.
- User extensions were switched on for the notch (`disable-user-extensions` false); the enabled list is the notch plus Ubuntu's dock, tiling and desktop icons. The user's other third-party extension was taken off the list at their request.

## Working principles

### 1. Think before coding
Don't assume. Don't hide confusion. Surface tradeoffs.
- State assumptions explicitly. If uncertain, ask rather than guess.
- Present multiple interpretations when ambiguity exists; don't pick silently.
- Push back when warranted. If a simpler approach exists, say so.
- Stop when confused. Name what's unclear and ask for clarification.

### 2. Simplicity first
Minimum code that solves the problem. Nothing speculative.
- No features beyond what was asked.
- No abstractions for single-use code.
- No "flexibility" or "configurability" that wasn't requested.
- No error handling for impossible scenarios.
- If 200 lines could be 50, rewrite it.

The test: would a senior engineer say this is overcomplicated? If yes, simplify.

### 3. Surgical changes
Touch only what you must. Clean up only your own mess.
- Don't "improve" adjacent code, comments, or formatting.
- Don't refactor things that aren't broken.
- Match existing style, even if you'd do it differently.
- If you notice unrelated dead code, mention it; don't delete it.
- Remove imports/variables/functions that your changes made unused. Don't remove pre-existing dead code unless asked.

The test: every changed line should trace directly to the user's request.

### 4. Goal-driven execution
Define success criteria. Loop until verified.

| Instead of... | Transform to... |
|---|---|
| "Add validation" | "Write tests for invalid inputs, then make them pass" |
| "Fix the bug" | "Write a test that reproduces it, then make it pass" |
| "Refactor X" | "Ensure tests pass before and after" |

For multi-step tasks, state a brief plan:

1. [Step] → verify: [check]
2. [Step] → verify: [check]
3. [Step] → verify: [check]

Each phase's "done when" list in `plan.md` is its success criteria.

## Machine facts (checked 2026-12-09)

- Ubuntu 26.04.1, GNOME Shell 50.1. `mutter-dev-bin` (devkit) and `playerctl` are installed.
- dGPU: RTX 3060 Mobile at PCI `0000:01:00.0`. iGPU: AMD Radeon 680M at `0000:05:00.0`. The user keeps the dGPU running: read it through NVML with no runtime_status guard.
- Rust 1.100.1 (edition 2024). zbus 6 replaces an existing bus-name owner by default; notchd turns that off.
- Firefox and Chromium are snaps; Google Chrome is a .deb.
- User is in the `docker` group.
- Ardia (Chromium 158, not a snap) exports MPRIS as `org.mpris.MediaPlayer2.chromium.instance<PID>` with `Identity` = `Ardia`, and sends artwork as an extension-less PNG in `/tmp`.
- CalendarServer event signature: `EventsAddedOrUpdated(a(ssxxa{sv}))`; `Since`/`Until` are single shared properties.
