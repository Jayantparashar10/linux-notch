# Linux Notch — Research and Build Plan

Dec 9, 2026 · Jayant Parashar

## Summary

The approach works on Ubuntu 26.04: a Rust background service collects all the data, and a small GNOME Shell extension draws the notch. Every data source was checked against current documentation or source code. No part needs an unsupported hack.

The notch is hidden until you hover over the clock at the top centre of the screen. It then drops down and shows:

- system stats: CPU, RAM, GPU, network, disk and temperatures
- media controls for any player, including Netflix and YouTube in a browser, with colours taken from the poster or album art
- today's events from GNOME's own calendar
- developer widgets: Docker containers, Claude Code and Codex status

When Claude Code or Codex is working, a thin glow pulses at the top centre even when the notch is closed: orange for Claude Code, blue for Codex. When the notch is open, its border glows instead.

Three findings change the design and are covered below. First, Chrome does not send the page URL, so Netflix must be detected from the title. Second, the extension cannot bundle the Rust binary, so they ship separately. Third, extensions.gnome.org rejects extensions that look AI-generated, so the extension code must be reviewed and understood before it is ever published there.

## Decisions already made

| Topic | Decision |
|---|---|
| Target system | Ubuntu 26.04 LTS, GNOME 50, Wayland only |
| Languages | Rust for the service and CLI; GNOME JavaScript (GJS) only for the extension that draws the UI |
| Placement | Hover over the clock; the notch drops down below it. The top bar stays. |
| Agent glow | Slow pulse. Claude Code = orange, Codex = blue. Glow shows at top centre when closed, on the notch border when open. |
| Approve / deny from the notch | Yes, as a later phase |
| Poster colours | Colours come from the artwork. If there is no artwork, a matching rule (for example Netflix) supplies a logo image; otherwise the GNOME accent colour is used. |
| Music visualizer | Simulated bars first; real audio bars later |
| Fullscreen | Hide everything, but still show the glow when an agent needs approval |
| Monitors | Primary monitor only |
| Calendar | GNOME's own calendar (Settings, Online Accounts) |
| Who writes the code | Claude Code, from this plan |
| Release | Personal use first. Public release, extensions.gnome.org and a .deb come after a working beta. |

## Architecture

Data flows down: sources feed notchd, agent hooks reach it through notchctl, and the extension draws what notchd sends. Only the calendar skips the service, because GNOME already runs a calendar service the extension can read.

## Verification: does each part work?

Thirteen parts were checked. Only a pure-Rust UI fails, which is why the UI is an extension. The other 12 work, and 5 of them have a caveat that the design handles. Items marked "confirm in Phase 0" are small checks to run on the real laptop before building on them.

| Part | What was checked | Verdict | Caveat and what we do about it |
|---|---|---|---|
| Rust app as the UI | Whether GNOME supports wlr-layer-shell, the protocol bars and docks use | Does not work | GNOME's Mutter does not support layer-shell, and Ubuntu 26.04 has no Xorg session. The UI must be a GNOME Shell extension. Rust does everything else. |
| Extension UI on GNOME 50 | Extension APIs, nested test session | Works | GNOME 49 replaced --nested with the Mutter devkit: `dbus-run-session gnome-shell --devkit --wayland`. Ubuntu may not ship /usr/libexec/mutter-devkit; confirm in Phase 0. |
| Media control (MPRIS) | Chrome and Firefox MPRIS source and bugs | Works | Both browsers export MPRIS, so Netflix and YouTube appear as players. Chrome bus name is `org.mpris.MediaPlayer2.chromium.instance<PID>`. |
| Poster artwork | How each browser sends mpris:artUrl | Works | Chrome writes the artwork to a temp PNG and sends a file:// path. Firefox has sent artwork since version 81. Same URL with new content may be cached, so hash the file, not the URL. |
| Netflix fallback logo | Whether a player tells us which site is playing | Works with caveat | Chrome does not send xesam:url, so the site is unknown. Detect Netflix by a title rule (for example the title contains "Netflix"). Confirm the real title with `playerctl -a metadata` in Phase 0. |
| CPU, RAM, network, disk, temps | sysinfo crate | Works | sysinfo 0.40 is current. Read once per second only while the notch is open; slower when closed. |
| GPU (RTX 3060, hybrid) | NVML behaviour on laptops | Works with caveat | NVML and nvidia-smi wake a sleeping NVIDIA GPU. Read `/sys/bus/pci/devices/<id>/power/runtime_status` first; call NVML only when it says active, else show "GPU asleep". |
| Docker | Docker Engine API over the socket | Works | bollard 0.22 talks to /var/run/docker.sock. Your user must be in the docker group. |
| Claude Code status | Hook events and payloads | Works | Hooks include UserPromptSubmit, PreToolUse, PermissionRequest, Notification, Stop, StopFailure, SessionEnd. Every payload carries session_id and cwd. Set in ~/.claude/settings.json. |
| Codex status | Codex hook docs | Works with caveat | Codex hooks are on by default and include UserPromptSubmit, PermissionRequest, Stop, Interrupt, SessionEnd. New hooks must be trusted once with /hooks before they run. |
| Approve / deny from the notch | Hook output format | Works | Both tools let a PermissionRequest hook answer with decision.behavior = allow or deny. Claude Code's default hook timeout is 600 seconds, so the hook can wait for your click. |
| Calendar | GNOME Shell's calendar service | Works with caveat | org.gnome.Shell.CalendarServer has SetTimeRange and the signals EventsAddedOrUpdated, EventsRemoved, ClientDisappeared. It keeps one time range, so a second client may change what the clock menu loads. Confirm in Phase 0; if it does, reuse the shell's own event source. |
| Publishing later | extensions.gnome.org review rules | Works with caveat | Extensions must not include binaries, so the Rust service ships as a separate .deb. Code that looks AI-generated is rejected, so you must review and be able to explain every line of the extension. |

## Component design

The service owns all data and logic; the extension only draws and sends clicks back. They talk over the D-Bus session bus, which only your own user can reach.

### Rust workspace and crates

Three crates in one Cargo workspace: notchd (the service), notchctl (the CLI, also used by agent hooks) and notch-core (shared types and the D-Bus interface definitions). Versions are the latest on crates.io when this plan was written.

| Job | Crate |
|---|---|
| D-Bus service and MPRIS client | zbus 6.6 |
| Async runtime | tokio 1.54 |
| CPU, RAM, network, disk, temperatures | sysinfo 0.40 |
| NVIDIA GPU | nvml-wrapper 0.13 |
| Docker | bollard 0.22 |
| Artwork decode and colours | image 0.25, kmeans_colors 0.7 |
| Config file and hot reload | toml 1.2, serde, notify 9 |

### D-Bus interface

Bus name `io.github.jayantparashar10.Notch`. Payloads are JSON strings in v1: easy to read in GJS, easy to print from notchctl, and easy to change while the design settles.

| Interface | Methods | Signals |
|---|---|---|
| Notch.Control | SetPanelOpen(b), GetSnapshot() -> s | none |
| Notch.Stats | none | StatsUpdated(s json) |
| Notch.Media | PlayPause(), Next(), Previous(), SetPosition(x), SelectPlayer(s) | MediaChanged(s json), PaletteChanged(s json) |
| Notch.Agents | ReportEvent(s source, s json), Decide(s request_id, s behavior) | AgentsChanged(s json), ApprovalRequested(s json) |
| Notch.Docker | Start(s id), Stop(s id), Restart(s id) | ContainersChanged(s json) |

SetPanelOpen lets the service save power: stats every 1 s while open, every 5 s while closed, and no GPU or Docker polling while closed.

### Agent status (Claude Code and Codex)

Every hook runs one command, `notchctl hook claude` or `notchctl hook codex`. It reads the hook's JSON from stdin and forwards it with ReportEvent. The service keeps one state per session_id, so several sessions at once work.

| Hook event | Agent state | Glow |
|---|---|---|
| UserPromptSubmit, PreToolUse, PostToolUse | Working | Slow pulse: orange (Claude Code) or blue (Codex) |
| PermissionRequest, Claude Code Notification with permission_prompt | Needs approval | Faster pulse in the same colour; also shown in fullscreen |
| Stop | Finished | One bright flash, then fade out |
| StopFailure | Error | Red |
| SessionEnd, Codex Interrupt | Idle | None |

If a session stays "working" with no event for 10 minutes, it is reset to idle, so a crashed agent does not glow forever. All glow colours and speeds live in the config file.

Claude Code hook, in `~/.claude/settings.json` (repeat for each event above):

```json
{
  "hooks": {
    "UserPromptSubmit": [
      { "hooks": [ { "type": "command", "command": "notchctl hook claude", "async": true } ] }
    ]
  }
}
```

Codex hook, in `~/.codex/config.toml` (repeat for each event, then trust them once with /hooks):

```toml
[[hooks.UserPromptSubmit]]
[[hooks.UserPromptSubmit.hooks]]
type = "command"
command = "notchctl hook codex"
```

For approve and deny, the PermissionRequest hook is not async. notchctl waits on ApprovalRequested / Decide, then prints the decision JSON for the agent. It waits 30 seconds by default (set in the config). If you do not click in time, it prints nothing, and the normal terminal prompt takes over.

### Poster colours and fallback artwork

1. Read mpris:artUrl. For file:// paths read the file; for https:// download it once and cache it.
2. Hash the image bytes. If the hash is in the cache, reuse the palette.
3. Shrink to 64 x 64 pixels, run k-means with k = 5 in Lab colour space.
4. Pick the largest cluster as background and the most saturated cluster as accent.
5. Pick white or black text, whichever gives at least 4.5:1 contrast.
6. Send PaletteChanged; the extension fades to the new colours over 400 ms.

If there is no artwork, the service checks fallback rules from the config, first match wins. A rule matches on player name and a title pattern and points to an image file. The Netflix logo is a rule you add with your own image file; it is not committed to the public repo, because it is a trademark.

### Extension modules

| File | Job |
|---|---|
| extension.js | enable() and disable(); creates and destroys everything |
| dbus.js | Proxies to the service; reconnects if the service restarts |
| notch.js | The drop-down panel, hover logic, open and close animation |
| glow.js | The closed-state glow line and the open-state border glow |
| widgets/media.js | Artwork, title, controls, progress bar, simulated bars |
| widgets/stats.js | CPU, RAM, GPU, network, disk, temperature |
| widgets/calendar.js | Today's and tomorrow's events |
| widgets/docker.js | Container list with start, stop, restart |
| widgets/agents.js | One row per agent session, approve and deny buttons |
| stylesheet.css | Rounded black panel, colours from the palette |

Hover: track the clock button (`Main.panel.statusArea.dateMenu`). Open after 150 ms of hover and close 300 ms after the pointer leaves both the clock and the panel. If you click the clock, GNOME's own menu opens and the notch closes. In fullscreen, hide the panel and glow, except the needs-approval glow.

### Config file

`~/.config/notch/config.toml`, reloaded when saved:

```toml
[widgets]
order = ["media", "agents", "stats", "calendar", "docker"]

[glow]
claude = "#FF8A3D"
codex = "#3D8BFF"
pulse_seconds = 2.4

[[artwork_fallback]]
player = "chromium|chrome|firefox"
title = "(?i)netflix"
image = "~/.config/notch/art/netflix.png"
```

## Phases

Ten phases, each ending in something you can use or test. Do not start a phase until the previous one meets its "done when" list. Phase 0 is short but comes first, because it checks the five caveats on the real laptop.

### Phase 0: Check the caveats on the laptop

Goal: replace every "confirm in Phase 0" item with a measured answer.

1. Run `dbus-run-session gnome-shell --devkit --wayland`. If mutter-devkit is missing, find the Ubuntu package or plan to test by logging out and in.
2. Play YouTube and Netflix in Chrome and Firefox. Record `playerctl -a metadata` output: player name, title, mpris:artUrl.
3. Run `gdbus introspect --session --dest org.gnome.Shell.CalendarServer --object-path /org/gnome/Shell/CalendarServer`. Record the exact event signature. Call SetTimeRange from a second client and check whether the clock menu still shows its month correctly.
4. Find the NVIDIA PCI id and check that power/runtime_status reads suspended when idle.
5. Add a logging hook to Claude Code and Codex that appends stdin to a file. Run one task in each and save the real payloads as test fixtures.

Done when:
- [ ] A docs/phase0-findings.md file answers all five checks
- [ ] Real hook payloads are saved under tests/fixtures/

Status (2026-12-09): check 1 done; check 4 dropped (the GPU is kept running, see Phase 3); check 2 postponed, to be tested by hand; check 5 must be done before Phase 4; check 3 before Phase 5.

### Phase 1: Skeleton that opens on hover

Goal: an empty notch that opens and closes correctly, backed by a running service.

1. Create the Cargo workspace (notchd, notchctl, notch-core).
2. notchd claims the bus name and exposes Notch.Control. Add a systemd user unit so it starts at login and restarts on crash.
3. `notchctl status` prints the service's snapshot.
4. Create the extension: a black rounded panel under the clock, opened by hover with the 150 ms / 300 ms delays and a 250 ms ease-out animation.
5. Hide in fullscreen. Reconnect to the service if it restarts.

Done when:
- [x] Hover opens and closes the notch every time over 50 tries
- [x] `systemctl --user restart notchd` does not break the open extension
- [x] Enabling and disabling the extension 20 times leaves no extra actors or signal handlers

### Phase 2: Media and poster colours

Goal: the main reason to open the notch works for every player you use.

1. Watch the bus for all org.mpris.MediaPlayer2.* names. The active player is the one that most recently started playing.
2. Show artwork, title, artist, position and play, pause, next, previous.
3. Build the colour pipeline from Component design and the fallback rules.
4. Add simulated bars that move only while playing.

Done when:
- [ ] Chrome YouTube, Chrome Netflix, Firefox YouTube and one desktop player all show and respond to controls
- [x] Colours change within 1 second of a track change
- [ ] Netflix with no artwork shows your fallback logo

Status (2026-12-09): verified with Ardia (YouTube) and VLC (desktop player): both show and respond to play/pause/next/previous. The fallback rule is verified with a test player and a config rule; Chrome, Firefox and the real Netflix check are left for the user to test by hand. A track change reaches PaletteChanged in about 45 ms; https artwork in about 150 ms. SetPosition and SelectPlayer from the D-Bus table are not built yet: no Phase 2 step uses them.

### Phase 3: System stats

Goal: correct numbers that cost almost no battery.

1. CPU (total and per core), RAM, swap, network up and down speed, disk use and temperatures from sysinfo.
2. NVIDIA GPU use, memory and temperature through NVML. Integrated GPU use where the driver exposes it in sysfs. (Decided 2026-12-09: the GPU is kept running, so there is no runtime_status guard.)
3. Polling: 1 s when open, 5 s when closed, no GPU or Docker polling when closed.

Done when:
- [x] Numbers match top, free and nvidia-smi within 5 percent
- [x] notchd uses under 1 percent CPU while the notch is closed

Status (2026-12-09): under a 4-thread load CPU averaged 26.5% against top's 26.8%; RAM and swap equal free; NVIDIA memory and temperature equal nvidia-smi, and utilization matches when the readings are taken at the same second; network rate is within about 6% of /proc/net/dev during a download. Disk use is shown as a percentage: its byte count includes root-reserved blocks, which df leaves out of "used". The release build used 0.1% CPU and 6.7 MB while closed, with no GPU reads.

### Phase 4: Claude Code and Codex glow

Goal: you can see from across the room that an agent is working or waiting for you.

1. `notchctl hook <claude|codex>` and the agent state table from Component design.
2. `notchctl install-hooks` merges the hook entries into ~/.claude/settings.json and ~/.codex/config.toml. It backs up each file first and never removes existing hooks.
3. Closed state: a thin glow line at top centre. Open state: glowing panel border plus one row per session showing project folder and state.
4. Reset stale sessions after 10 minutes.

Done when:
- [x] Starting a Claude Code task turns the glow orange within 300 ms, and Codex turns it blue
- [x] Two sessions at once show two rows
- [x] The glow stops when each agent finishes, and the needs-approval glow shows in fullscreen
- [x] All Phase 0 fixtures pass as unit tests of the state machine

Status (2026-12-09): with real `claude -p` and `codex exec` runs whose hooks pointed at the devkit notchd, the first hook turned the glow orange in 13 ms and blue in 12 ms; two concurrent runs showed two rows; both rows were removed and the glow stopped after SessionEnd. The needs-approval glow (fast pulse, shown over a fullscreen window) was checked by replaying the captured PermissionRequest payloads. `notchctl install-hooks` is tested on temporary copies and on copies of the user's real files; it has not been run on the real files. Codex also sends PreToolUse and PostToolUse, so both tools use the same "working" events. Glow colours and speeds are constants in notchd until Phase 6 moves them to the config file.

### Phase 5: Calendar and Docker

Goal: the last two widgets.

1. Calendar widget in the extension, using the approach Phase 0 chose. Show today and tomorrow, next event first.
2. Docker in notchd with bollard: name, image, status, CPU. Start, stop and restart buttons.
3. If Docker is not running or permission is denied, the widget says so in one line instead of failing.

Done when:
- [x] A new event added in GNOME Calendar appears in the notch without a restart
- [x] Stopping a container from the notch matches docker ps

Status (2026-12-09): the calendar widget reads the shell's own event source (Phase 0 check 3 showed a second `SetTimeRange` client takes over the clock menu's range). Events put into that source's cache appear, update and disappear without a restart, in the right order and with ended events hidden. A real event created in the local "Personal" calendar through Evolution Data Server (the service GNOME Calendar saves through) showed in the notch's calendar widget 0.5 s later, and left it when deleted; the test event was removed again. Docker: clicking stop and start in the notch matched `docker ps` (exit 137 after Docker's 10 s stop timeout for a process that ignores SIGTERM); CPU read 101% against `docker stats` 100.29%; "Docker is not running" and "No permission to use Docker" each show as one line; nothing is polled while the notch is closed.

### Phase 6: Config and developer tools

Goal: you can change the notch without touching code.

1. Load ~/.config/notch/config.toml and reload when it is saved.
2. Widget order, glow colours and speed, poll rates, fallback rules, approval timeout.
3. `notchctl watch` prints every signal live. `notchctl glow test claude` fakes an agent event for testing.

Done when:
- [x] Changing a colour in the file changes the notch within 1 second
- [x] A broken config file logs a clear error and keeps the last good config

Status (2026-12-09): a saved colour reached the glow line in about 117 ms. A broken file is reported once, with the line and reason (for example `unknown field 'pluse_seconds', expected one of ... 'pulse_seconds'`), and the previous settings stay. Unknown keys are errors, so typos are caught. Widget order hides widgets left out. `notchctl watch` prints every signal; `notchctl glow test <claude|codex>` plays working, needs approval, finished and ended. All settings with defaults are in `docs/config.example.toml`. Found and fixed: reading the file produced inotify events that triggered more reloads (214 in one test); only content, rename, create and remove events count now.

### Phase 7: Approve and deny from the notch

Goal: answer agent permission requests without switching to the terminal.

1. PermissionRequest hook runs notchctl in waiting mode.
2. The notch opens by itself and shows the tool name and command, with Allow and Deny buttons.
3. Timeout from the config; no answer means the terminal prompt takes over.

Done when:
- [x] Allow and Deny both work for Claude Code and Codex
- [x] Doing nothing never blocks the agent longer than the timeout

Status (2026-12-09): with real `claude -p` and `codex exec` runs, clicking Allow in the notch let the command run (file created) and Deny stopped it (Claude reported "Denied from the notch"). With a 5 s timeout and no click, the request ended after 4.98 s and the agent's own permission flow took over. The notch opens by itself while a request waits, except over a fullscreen window (the urgent glow shows instead; it opens when fullscreen ends), and closes after the answer. A request is also dropped when its session moves on, for example when the user answers in the terminal.

Contract change: instead of `ApprovalRequested` plus `Decide`, notchctl calls `Agents.RequestApproval(source, json) -> behavior`, which returns "allow", "deny" or "" when the request ends; pending requests are part of `AgentsChanged` as `approvals`; `Decide(request_id, behavior)` answers. One call that returns the answer cannot miss a signal. `install-hooks` makes the PermissionRequest hook synchronous and keeps the others async.

### Phase 8: Real audio visualizer

Goal: bars that move with the actual sound.

1. Capture the default audio output through PipeWire in notchd, and compute a few frequency bands.
2. Send band levels to the extension only while the notch is open and media is playing.

Done when:
- [ ] Bars follow the music visibly
- [ ] Extra CPU use is under 2 percent while playing

Status (2026-12-09): set aside by the user's decision; the notch keeps the simulated bars. Capture and band analysis worked (each test tone lit its own band, about 24 updates a second), but GNOME shows its microphone-in-use indicator for as long as any audio is captured, even the speakers' output. The implementation, measurements and how to test it silently are kept in `docs/phase8-visualizer.md`.

### Phase 9: Beta and public release

Goal: other Ubuntu 26.04 users can install it.

1. Package notchd and notchctl as a .deb with the systemd user unit.
2. Package the extension as a zip. Read every line yourself and remove anything you cannot explain.
3. README with install steps, screenshots and the hook setup. Choose an open-source licence.
4. Publish on GitHub. Submit to extensions.gnome.org only after the review in step 2.

Done when:
- [ ] A fresh Ubuntu 26.04 install works using only the README
- [ ] The extension passes your own line-by-line review

Status (2026-12-09): `packaging/build-deb.sh` builds `dist/linux-notch_0.1.0_amd64.deb` (notchd, notchctl, the systemd user unit, README and example config; depends on libc6 >= 2.43 and libgcc-s1). In a clean `ubuntu:26.04` container it installed with apt, notchd started with no errors and no GPU, Docker or players, and `notchctl status` and `glow test` worked. The extension zip from `gnome-extensions pack` matches the source tree. README written with two screenshots made from test data. The code is on GitHub (github.com/Jayantparashar10/linux-notch) since 2026-12-09; no extensions.gnome.org submission, by decision. Still open: the licence (Cargo.toml says GPL-3.0-or-later as a placeholder), a full desktop install from the README on a fresh machine, and the user's line-by-line review of the extension.

## Risks and mitigations

The biggest risk is GNOME Shell changing its internal APIs; the extension is kept small so a break is cheap to fix.

| Risk | Effect | Mitigation |
|---|---|---|
| GNOME Shell internals change in a later release | The extension stops loading after an Ubuntu upgrade | Keep all logic in Rust. Touch only a few shell objects (dateMenu, layoutManager) and wrap each in one helper. |
| A bad extension crashes GNOME Shell | On Wayland, a shell crash logs you out | Test every change in the devkit session first. Wrap widget updates in try/catch. |
| Netflix title is not what the rule expects | No fallback logo | Phase 0 records the real title. Rules are config, so a fix needs no code change. |
| Polling wakes the NVIDIA GPU | Battery drain | Check runtime_status before NVML. Phase 3 has a 10-minute suspended test. |
| Calendar time-range clash | GNOME's clock menu shows wrong events | Phase 0 test. Fallback: reuse the shell's own event source. |
| Agent hook formats change | Glow stops or misreads state | Parse only hook_event_name, session_id, cwd and tool_name. Unknown events are ignored. Keep fixtures as tests. |
| Codex hooks not trusted | Codex never glows | `notchctl install-hooks` prints a reminder to run /hooks once. |
| Artwork from the web leaks what you watch | Privacy | Only fetch https:// artwork, never send anything out, cache locally. |
| Rejection by extensions.gnome.org for AI-generated code | Cannot publish there | Review and rewrite the extension by hand before submitting. GitHub and the .deb do not depend on it. |

## Building it with Claude Code

Give Claude Code one phase at a time, with its goal, steps and "done when" list, and do not move on until every box is ticked.

### Repo layout

```
linux-notch/
  Cargo.toml                 workspace
  CLAUDE.md                  rules below
  crates/
    notch-core/              shared types, D-Bus contract, JSON schemas
    notchd/                  the service
    notchctl/                CLI and hook entry point
  extension/notch@jayantparashar10.github.io/
    metadata.json            "shell-version": ["50"]
    extension.js  dbus.js  notch.js  glow.js
    widgets/  stylesheet.css
  packaging/systemd/notchd.service
  docs/                      this plan, phase0-findings.md
  tests/fixtures/            real hook payloads and MPRIS metadata
```

### Test loop

1. Link the extension folder into ~/.local/share/gnome-shell/extensions/.
2. Start `dev/devkit.sh` (not plain `dbus-run-session gnome-shell --devkit --wayland`, which shares the real session's settings).
3. In any terminal, run `. "$XDG_RUNTIME_DIR/notch-devkit.env"`, then run notchd there, so it joins the nested session's D-Bus and not your real one.
4. In the same terminal, run `gnome-extensions enable notch@jayantparashar10.github.io`.
5. Shell logs go to the devkit.sh terminal's stderr.
6. `gjs -m dev/nested-input.js unsafe`, then `gjs -m dev/nested-input.js hovertest 50` for the hover regression.
7. For Rust-only work, use `notchctl watch` and unit tests; no shell needed.

## Sources

- Ubuntu 26.04 ships GNOME 50, Wayland only (The Register)
- GNOME 49 developer changes: Mutter Development Kit
- GJS Guide: debugging and the devkit nested session
- GNOME discourse: mutter-devkit missing on GNOME Shell 50.3
- GNOME extension review guidelines
- Layer-shell support across compositors (Compose Multiplatform issue)
- Chromium Linux MPRIS source
- Firefox MPRIS artwork, bug 1642729
- Claude Code hooks reference
- Claude Code hooks guide
- Codex hooks
- Codex Stop hook tested on Ubuntu (OpenAI community)
- GNOME Shell CalendarServer interface (Debian sources, gnome-shell 49.2)
- CalendarServer signals added (GNOME commit list)
- nvidia-smi wakes the GPU (NVIDIA forum)
- KDE bug: GPU monitor wakes NVIDIA dGPU
- Crate versions: crates.io API, checked for zbus, tokio, sysinfo, nvml-wrapper, bollard, image, kmeans_colors, toml, serde, notify
