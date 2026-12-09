#!/bin/sh
# Nested GNOME Shell for testing, with its own dconf database so
# enabling extensions here never touches the real session.
# To run a command against the nested session:
#   . "$XDG_RUNTIME_DIR/notch-devkit.env"; gnome-extensions list
cd "$(dirname "$0")" || exit 1
export DCONF_PROFILE="$PWD/dconf-profile"
exec dbus-run-session sh -c 'printf "export DBUS_SESSION_BUS_ADDRESS=%s\nexport DCONF_PROFILE=%s\n" "$DBUS_SESSION_BUS_ADDRESS" "$DCONF_PROFILE" > "$XDG_RUNTIME_DIR/notch-devkit.env"; exec gnome-shell --devkit --wayland'
