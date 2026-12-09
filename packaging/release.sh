#!/bin/sh
# Builds dist/linux-notch-x86_64-linux.tar.gz for a GitHub release and signs it with the
# release key. Locally minisign asks for the key's password. The release workflow instead
# sets MINISIGN_KEY_FILE and MINISIGN_PASSWORD from repository secrets.
set -eu
umask 022
cd "$(dirname "$0")/.."

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
asset=linux-notch-x86_64-linux.tar.gz
extension=extension/notch@jayantparashar10.github.io
grep -q "\"version-name\": \"$version\"" "$extension/metadata.json" || {
    echo "metadata.json version-name must be $version, as in Cargo.toml" >&2
    exit 1
}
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
(cd "$extension" && zip -qr "$dir/notch@jayantparashar10.github.io.shell-extension.zip" .)
echo "$version" > "$dir/VERSION"

mkdir -p dist
tar -C "$stage" --owner=0 --group=0 -czf "dist/$asset" linux-notch
if [ -n "${MINISIGN_KEY_FILE:-}" ]; then
    printf '%s\n' "${MINISIGN_PASSWORD:-}" |
        minisign -S -s "$MINISIGN_KEY_FILE" -m "dist/$asset" -t "linux-notch $version"
else
    minisign -Sm "dist/$asset" -t "linux-notch $version"
fi
minisign -Vm "dist/$asset" -P "$(sed -n 2p minisign.pub)" >/dev/null

echo "Release v$version is in dist/ and signed with the key in minisign.pub."
