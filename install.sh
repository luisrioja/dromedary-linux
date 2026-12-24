#!/bin/sh
# Builds Dromedary and installs it for this user, without root:
#   ./install.sh              install in ~/.local
#   ./install.sh --uninstall  remove it (settings and downloads stay)
# On Arch, `cd packaging/git && makepkg -si` makes a proper package instead.
set -eu
cd "$(dirname "$(readlink -f "$0")")"
prefix=${PREFIX:-$HOME/.local}
id=com.luisrioja.Dromedary

refresh() {
    update-desktop-database -q "$prefix/share/applications" 2>/dev/null || true
    gtk-update-icon-cache -qtf "$prefix/share/icons/hicolor" 2>/dev/null || true
    systemctl --user daemon-reload 2>/dev/null || true
}

if [ "${1:-}" = --uninstall ]; then
    systemctl --user disable --now dromedary-podcasts.timer 2>/dev/null || true
    rm -f "$prefix/bin/dromedary" \
        "$prefix/share/applications/$id.desktop" \
        "$prefix/share/metainfo/$id.metainfo.xml" \
        "$prefix/share/icons/hicolor/scalable/apps/$id.svg" \
        "$prefix/share/licenses/dromedary/LICENSE.lucide" \
        "$prefix/share/systemd/user/dromedary-podcasts.service" \
        "$prefix/share/systemd/user/dromedary-podcasts.timer"
    refresh
    echo "Dromedary removed."
    exit
fi

missing=
for tool in cargo pkg-config glib-compile-resources; do
    command -v "$tool" >/dev/null || missing="$missing $tool"
done
if [ -z "$missing" ]; then
    for library in "gtk4 >= 4.14" "libadwaita-1 >= 1.5" "mpv >= 2.0" libsecret-1; do
        pkg-config --exists "$library" || missing="$missing ($library)"
    done
fi
if [ -n "$missing" ]; then
    echo "Missing:$missing" >&2
    echo "Arch:   sudo pacman -S --needed rust gtk4 libadwaita mpv libsecret" >&2
    echo "Debian: sudo apt install rustup libadwaita-1-dev libmpv-dev libsecret-1-dev libglib2.0-dev-bin" >&2
    echo "Fedora: sudo dnf install cargo libadwaita-devel mpv-devel libsecret-devel glib2-devel" >&2
    exit 1
fi

cargo build --release --locked
packaging/install-files.sh "${CARGO_TARGET_DIR:-target}/release/dromedary" "$prefix"
refresh
echo "Installed in $prefix/bin/dromedary"
case ":$PATH:" in *":$prefix/bin:"*) ;; *) echo "Add $prefix/bin to your PATH to use it from the terminal." ;; esac
