#!/bin/sh
# Installs Linux Notch for the current user from the latest GitHub release:
#   curl -fsSL https://raw.githubusercontent.com/Jayantparashar10/linux-notch/main/install.sh | sh
# Everything goes into your home folder; no root is needed. After this, notchctl installs
# signed updates once a day.
set -eu

repo=Jayantparashar10/linux-notch
asset=linux-notch-x86_64-linux.tar.gz
# The release key; the same as minisign.pub in the repository.
key=RWQH2jXZ4/a/5DC5KQA2X4pCypb06tGYSUvzsXx0iURG39rlWymo0QR/

[ "$(uname -m)" = x86_64 ] || { echo "Linux Notch is built for x86_64 only." >&2; exit 1; }

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
url="https://github.com/$repo/releases/latest/download/$asset"
echo "Downloading the latest Linux Notch release"
curl -fsSL -o "$tmp/$asset" "$url"
curl -fsSL -o "$tmp/$asset.minisig" "$url.minisig"

if command -v minisign >/dev/null 2>&1; then
    minisign -Vm "$tmp/$asset" -P "$key" >/dev/null || {
        echo "The signature does not match; nothing was installed." >&2
        exit 1
    }
fi

# notchctl checks the signature again with the key built into it, then installs.
tar -xzf "$tmp/$asset" -C "$tmp" linux-notch/bin/notchctl
if [ -r /dev/tty ]; then
    "$tmp/linux-notch/bin/notchctl" install "$tmp/$asset" < /dev/tty
else
    "$tmp/linux-notch/bin/notchctl" install "$tmp/$asset"
fi
