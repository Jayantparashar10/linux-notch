# Linux Notch

A notch for GNOME Shell 50 on Ubuntu 26.04. Hover over the clock and a panel drops down below it with what is playing, what your coding agents are doing, system load, your next calendar events and your Docker containers. When Claude Code or Codex is working, a thin line glows at the top of the screen even while the notch is closed: orange for Claude Code, blue for Codex.

![The notch open under the clock](docs/screenshots/notch.png)

When an agent asks for permission, the notch opens by itself so you can answer without going back to the terminal.

![An approval card in the notch](docs/screenshots/approval.png)

It has two parts. `notchd` is a small Rust service that collects everything and serves it on the session D-Bus. The GNOME Shell extension only draws what `notchd` sends and passes your clicks back. `notchctl` is the command-line tool, and it is also what the agent hooks run.

## What it shows

Media: the player that most recently started playing (browsers included, through MPRIS), with artwork, title, progress and play, pause, next and previous. The notch takes its colours from the artwork: the largest colour area becomes the background, the most saturated one the accent, and the text is black or white, whichever reads better.

Agents: one row per Claude Code or Codex session, named after its project folder. The glow pulses slowly while an agent works, faster while it waits for your approval, flashes once when it finishes and turns red after an API error. A permission request shows the tool and the command with Allow and Deny buttons.

System: CPU (total and per core) and its temperature, memory, swap, NVIDIA and integrated GPU load and temperature, network speed and free disk space. It refreshes every second while the notch is open and every five seconds while it is closed; GPUs and Docker are only read while it is open.

Calendar: the events left today and tomorrow, from the calendars in GNOME Settings, Online Accounts. The calendar icon next to the date opens a small month view; days with events are underlined.

Docker: your containers with their CPU use, and start, stop and restart buttons.

## Requirements

- Ubuntu 26.04 with GNOME Shell 50 (Wayland).
- To build: a stable Rust toolchain (`rustup`), 1.95 or newer.
- For Docker: your user in the `docker` group.
- For agents: Claude Code, or Codex CLI 0.175 or newer (older Codex versions have no hooks).

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/Jayantparashar10/linux-notch/main/install.sh | sh
```

This downloads the latest release, checks its signature and installs everything in your home folder: `notchd` and `notchctl` in `~/.local/bin`, the service and a daily update timer in `~/.config/systemd/user`, and the extension. No root is needed. If GNOME's user extensions are switched off, it asks before switching them on. Then log out and back in; GNOME on Wayland only loads new extensions at login.

`notchctl status` checks that the service is running.

### Updates

Once a day, `notch-update.timer` runs `notchctl update`. It asks GitHub for the latest release and, if it is newer, downloads it, checks its signature against the key built into `notchctl` and installs it. The service restarts at once; a new extension loads at your next login, and until then the notch asks you to log out and back in. A release that is not signed with the Linux Notch key is refused, and nothing is changed.

Update now with `notchctl update`, or from the notch: the gear icon in its top-right corner opens Settings, where the App Update tab shows the installed and latest versions, checks or installs on request, and turns automatic updates on or off (the same as `systemctl --user enable|disable --now notch-update.timer`). The About tab shows the versions of the display and the service.

### Building from source

```sh
./packaging/build-deb.sh
sudo apt install ./dist/linux-notch_*_amd64.deb
systemctl --user enable --now notchd
gnome-extensions pack extension/notch@jayantparashar10.github.io --force --out-dir=dist \
    --extra-source=dbus.js --extra-source=notch.js --extra-source=glow.js --extra-source=widgets
gnome-extensions install dist/notch@jayantparashar10.github.io.shell-extension.zip
```

The package does not update itself; use one or the other.

## Connect Claude Code and Codex

```sh
notchctl install-hooks
```

This adds `notchctl hook claude` to `~/.claude/settings.json` and `notchctl hook codex` to `~/.codex/config.toml`. Each file is copied to `<file>.notch-backup-<time>` first, existing hooks are left alone, and running it again adds nothing. Codex only runs hooks you have trusted, so open Codex once and run `/hooks`.

The permission hook waits for your answer in the notch, up to `approval.timeout_seconds` (30 by default). Until you answer or the time runs out, the agent's own prompt does not appear; after the timeout it does. Every other hook runs in the background and returns at once. If `notchd` is not running, the hooks do nothing and never stop the agent.

To remove the hooks, restore the backup or delete the entries that run `notchctl hook`.

## Settings

Copy [docs/config.example.toml](docs/config.example.toml) to `~/.config/notch/config.toml` and change what you need. Every setting is optional. `notchd` reloads the file when you save it; if the file has a mistake, it keeps the previous settings and logs the reason:

```sh
journalctl --user -u notchd -f
```

You can choose which widgets appear and in what order, the glow colours and speeds, the refresh intervals, the approval timeout, and fallback artwork for players that send none (for example a logo of your own for a streaming site, matched by player and title).

## Commands

| Command | What it does |
|---|---|
| `notchctl status` | Prints everything `notchd` knows, as JSON |
| `notchctl watch` | Prints every update `notchd` sends, as it happens |
| `notchctl glow test claude` | Plays a short fake session (working, needs approval, finished) to check the glow; `codex` works too |
| `notchctl install-hooks` | Connects Claude Code and Codex, as above |
| `notchctl hook claude` | What the hooks run; reads the hook's JSON on stdin |
| `notchctl update` | Installs the latest release if it is newer |
| `notchctl install <file>` | Installs a downloaded release (its `.minisig` must be next to it) |

## Privacy

Everything stays on your computer. `notchd` downloads artwork only when a player gives an `https://` address for it, and only that image; plain `http://` is refused. Artwork is kept in `$XDG_RUNTIME_DIR/notch/art`, which is cleared when you log out. The bars next to the media controls are animated, not taken from your audio, so nothing is recorded. Agent hooks pass the event to `notchd` on the session bus and nowhere else. Once a day the update timer asks GitHub for the latest release; no information about you or your computer is sent.

## Known limits

- Only the primary monitor.
- Over a fullscreen window the notch stays hidden; only the glow for a pending permission request is shown.
- The calendar reads the events GNOME has already loaded for the clock menu's month. Asking the calendar service for a different range would change what the clock menu shows, so the notch never does.
- Firefox and Chromium installed as snaps may send artwork from a folder only the snap can read; the notch then shows a placeholder.
- VLC appears twice in the player list, because it registers two D-Bus names.

## Development

```
crates/notch-core   the D-Bus contract: names, JSON types, client proxies
crates/notchd       the service
crates/notchctl     the command-line tool and hook entry point
extension/          the GNOME Shell extension
packaging/          the .deb build script and systemd user unit
dev/                tools for testing in a nested GNOME Shell
tests/fixtures/     real hook payloads and media metadata
```

```sh
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

Test extension changes in a nested GNOME Shell, never in your own session: on Wayland a crash in the shell logs you out. `dev/devkit.sh` starts one with its own settings database, so enabling the extension there does not enable it in your session.

```sh
ln -s "$PWD/extension/notch@jayantparashar10.github.io" ~/.local/share/gnome-shell/extensions/
dev/devkit.sh &
. "$XDG_RUNTIME_DIR/notch-devkit.env"   # points this terminal at the nested session
cargo run -p notchd &
gnome-extensions enable notch@jayantparashar10.github.io
gjs -m dev/nested-input.js unsafe        # lets org.gnome.Shell.Eval inspect the nested shell
gjs -m dev/nested-input.js hovertest 20  # opens and closes the notch 20 times
```

Extension changes need a restart of the nested shell. `dev/fake-player.js` provides a scripted media player for tests.

## Making a release

1. Set the new version in `Cargo.toml` (`[workspace.package] version`) and in `extension/notch@jayantparashar10.github.io/metadata.json` (`version-name`), and commit.
2. Push a tag for it: `git tag v0.2.1 && git push origin v0.2.1`.

The Release workflow (`.github/workflows/release.yml`) then runs the tests, builds the release tarball and the .deb, signs the tarball and publishes a GitHub release. Installed copies pick it up within a day. It needs two repository secrets: `MINISIGN_SECRET_KEY`, the contents of the minisign secret key file, and `MINISIGN_PASSWORD`, its password. `packaging/release.sh` does the same build and signing on your own computer.

## Licence

Not chosen yet.
