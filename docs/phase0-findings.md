# Phase 0 findings

Measured on the real laptop (Ubuntu 26.04.1, GNOME Shell 50.1).

## 1. Devkit nested session

Works. `/usr/libexec/mutter-devkit` comes from the `mutter-dev-bin` package (50.1-0ubuntu2.5). `dbus-run-session gnome-shell --devkit --wayland` starts a nested GNOME Shell 50.1 in a window.

Problem found: the nested shell shares the real session's dconf database (`~/.config/dconf/user`). `gnome-extensions enable` in the nested session would also enable the extension in the real session at next login. Two dconf services writing one file also overwrite each other's changes.

Fix: `dev/devkit.sh` starts the nested shell with `DCONF_PROFILE=dev/dconf-profile`, which points at a separate database, `~/.config/dconf/notchdevkit`. Verified: a key written in the nested session does not change the real session.

- The database name must not contain `-`: dconf puts it in a D-Bus object path, and an invalid path makes `gsettings set` hang.
- No terminal inside the nested session is needed. The script writes `$XDG_RUNTIME_DIR/notch-devkit.env`; `. "$XDG_RUNTIME_DIR/notch-devkit.env"` in any terminal points `gnome-extensions`, `gsettings` and notchd at the nested session. Both variables in that file are required; the bus address alone writes to the real database.
- Stop the nested session by closing its window or killing the nested `gnome-shell` only. Killing `dbus-run-session` leaves its dbus-daemon and dconf-service running.

Found while testing Phase 1:

- Extension code changes need a nested shell restart; disable/enable reuses the cached modules.
- `dev/nested-input.js` drives the nested shell through Mutter's RemoteDesktop API: unsafe mode (so `org.gnome.Shell.Eval` works), pointer moves, and an automated hover test. Keys must be sent as evdev keycodes; keysyms are ignored. Absolute pointer motion needs a screencast stream of `Meta-0` created before the session starts.
- If the devkit viewer window is hidden or minimized, the nested shell can stop painting: no animation advances and GTK clients never resize. Keep the window visible while testing.
- GTK4 apps inside the nested shell crash with a Vulkan "device lost" error. Start them with `GSK_RENDERER=cairo WAYLAND_DISPLAY=wayland-1`.

## 2. Browser MPRIS metadata

### Ardia (Chromium 158, installed outside snap) — YouTube, 2026-12-09

Fixture: `tests/fixtures/mpris/ardia-youtube.txt`

- Bus name: `org.mpris.MediaPlayer2.chromium.instance<PID>` (PID of the main ardia process). The bus name says `chromium`, not `ardia`.
- `Identity`: `Ardia`. Player rules must match on Identity, not the bus name, to tell Ardia, Chrome and Chromium apart.
- `mpris:artUrl`: `file:///tmp/.org.chromium.Chromium.XXXXXX`. A PNG with no file extension, mode 0600, owned by the user. notchd runs as the same user, so it can read it. Detect the format from the bytes, not the name.
- Artwork is the YouTube thumbnail, 150 x 83 (landscape, small).
- No `xesam:url`. The title is the video title only; it does not contain "YouTube".
- `xesam:album` is an empty string; `xesam:artist` is the channel name.

### Found in Phase 2

- `org.mpris.MediaPlayer2.playerctld` (from the playerctl package) re-exports the active player; notchd ignores it.
- VLC registers two names, `org.mpris.MediaPlayer2.vlc` and `...vlc.instance<PID>`, from two connections. Both control the same VLC; they appear as two players.
- VLC sends embedded cover art as a `file://` path it extracted; notchd running as the user can read it.
- Snap players reject D-Bus calls from callers with an AppArmor label other than unconfined (seen as "Access denied" from a shell under Claude Code). The systemd notchd is unconfined and works.

### Still to record (postponed by the user; to be tested by hand)

- Google Chrome (.deb): YouTube, Netflix
- Firefox (snap): YouTube, Netflix; check that the artUrl file is readable from outside the snap

## 3. Calendar time range

Done (2026-12-09) in the devkit session. Signature: `EventsAddedOrUpdated(a(ssxxa{sv}))`, `EventsRemoved(as)`, `ClientDisappeared(s)`; properties `Since`, `Until`, `HasCalendars`.

The clash is real. A second client calling `SetTimeRange(2020-01-01, 2020-02-01)` moved the server's single range away from the shell's six-week window at once, and the range stayed on 2020 after that client disconnected. The shell's `DBusEventSource` only calls `SetTimeRange` when its own range changes, so it never notices; and it applies `EventsRemoved` from the server whoever caused them. (No events existed in the window, so lost events could not be shown directly; the range move is what causes them.)

Decision: the extension reads `Main.panel.statusArea.dateMenu._eventSource` (`getEvents(begin, end)` and its `changed` signal) and never calls `SetTimeRange` or `requestRange`. The shell keeps the range on the visible month grid, which normally covers today and tomorrow. `_eventSource` is private, so it is read in one place.

## 4. NVIDIA runtime suspend

Dropped (2026-12-09): the user keeps the NVIDIA GPU running, so notchd reads it through NVML without checking runtime_status.

## 5. Agent hook payloads

Done (2026-12-09) with Claude Code 2.1.339 and Codex CLI 0.175.0 (upgraded from 0.1.2504161551, which had no hooks). Fixtures in `tests/fixtures/hooks/`, one JSON object per line:

- `claude-task.jsonl`, `codex-task.jsonl`: SessionStart, UserPromptSubmit, PreToolUse (Bash), PostToolUse, Stop, SessionEnd.
- `claude-permission.jsonl`, `codex-permission.jsonl`: the same, with PermissionRequest instead of PostToolUse.

How they were captured, without touching the user's config: `claude -p ... --settings <file with logging hooks>`, and `codex exec --dangerously-bypass-hook-trust` with `CODEX_HOME` set to a temporary folder (auth.json symlinked).

- Both tools send `session_id`, `cwd`, `hook_event_name` on every event, and `tool_name`, `tool_input.command` on tool events. Codex adds `turn_id` and `model`.
- PermissionRequest fires in non-interactive mode too (`claude -p`, `codex exec` with `approval_policy = "on-request"`). Codex adds `tool_input.description`.
- Codex has more events than the plan listed: PreToolUse and PostToolUse also exist. Its PermissionRequest decision JSON is the same as Claude Code's.
- The model in `~/.codex/config.toml` (`gpt-5.3-codex`) is rejected by Codex 0.175.0 with a ChatGPT login; the test used the default model.
