#!/bin/sh
# Builds dist/linux-notch-x86_64-linux.tar.gz for a GitHub release and signs it with the
# release key; minisign asks for the key's password. Publishing is a separate step.
set -eu
umask 022
cd "$(dirname "$0")/.."

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
asset=linux-notch-x86_64-linux.tar.gz
[ -z "$(git status --porcelain)" ] || echo "warning: the working tree has uncommitted changes" >&2

cargo test --locked -q
cargo build --release --locked

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
dir="$stage/linux-notch"
install -Dm755 target/release/notchd "$dir/bin/notchd"
install -Dm755 target/release/notchctl "$dir/bin/notchctl"
for unit in notchd.service notch-update.service notch-update.timer; do
    install -Dm644 "packaging/systemd/$unit" "$dir/systemd/$unit"
done
gnome-extensions pack extension/notch@jayantparashar10.github.io --force --out-dir="$dir" \
    --extra-source=dbus.js --extra-source=notch.js --extra-source=glow.js --extra-source=widgets
echo "$version" > "$dir/VERSION"

mkdir -p dist
tar -C "$stage" --owner=0 --group=0 -czf "dist/$asset" linux-notch
minisign -Sm "dist/$asset" -t "linux-notch $version"
minisign -Vm "dist/$asset" -P "$(sed -n 2p minisign.pub)" >/dev/null

echo
echo "Release v$version is in dist/ and signed. To publish it:"
echo "  git tag v$version && git push origin v$version"
echo "  gh release create v$version dist/$asset dist/$asset.minisig --title v$version --notes '...'"
