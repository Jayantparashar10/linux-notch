#!/bin/sh
# Builds dist/linux-notch_<version>_amd64.deb: notchd, notchctl and the systemd user unit.
set -eu
umask 022
cd "$(dirname "$0")/.."

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
cargo build --release --locked

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
chmod 755 "$stage"
install -Dm755 target/release/notchd "$stage/usr/bin/notchd"
install -Dm755 target/release/notchctl "$stage/usr/bin/notchctl"
install -d "$stage/usr/lib/systemd/user"
sed 's|^ExecStart=.*|ExecStart=/usr/bin/notchd|' packaging/systemd/notchd.service \
    > "$stage/usr/lib/systemd/user/notchd.service"
install -Dm644 README.md "$stage/usr/share/doc/linux-notch/README.md"
install -Dm644 docs/config.example.toml "$stage/usr/share/doc/linux-notch/config.example.toml"

install -d "$stage/DEBIAN"
cat > "$stage/DEBIAN/control" <<CONTROL
Package: linux-notch
Version: $version
Architecture: amd64
Maintainer: Jayant Parashar
Depends: libc6 (>= 2.43), libgcc-s1
Recommends: gnome-shell (>= 50)
Section: utils
Priority: optional
Installed-Size: $(du -sk "$stage/usr" | cut -f1)
Description: data service for the Linux Notch GNOME Shell extension
 notchd follows media players, system load, Claude Code and Codex sessions
 and Docker containers, and serves them over the session D-Bus to the
 Notch extension. notchctl shows its state and connects agent hooks to it.
CONTROL

mkdir -p dist
dpkg-deb --root-owner-group --build "$stage" "dist/linux-notch_${version}_amd64.deb"
