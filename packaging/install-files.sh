#!/bin/sh
# Copies the built app into a prefix: install-files.sh BINARY PREFIX [DESTDIR]
# Used by install.sh and the PKGBUILD, so both install the same files.
set -eu
binary=$1 prefix=$2 root="${3:-}$2"
here=$(dirname "$(readlink -f "$0")")/..
id=com.luisrioja.Dromedary

install -Dm755 "$binary" "$root/bin/dromedary"
install -Dm644 "$here/data/$id.desktop" "$root/share/applications/$id.desktop"
install -Dm644 "$here/data/$id.metainfo.xml" "$root/share/metainfo/$id.metainfo.xml"
install -Dm644 "$here/data/$id.svg" "$root/share/icons/hicolor/scalable/apps/$id.svg"
install -Dm644 "$here/data/icons/LICENSE.lucide" "$root/share/licenses/dromedary/LICENSE.lucide"
units=lib/systemd/user
case $prefix in "${HOME:-/nonexistent}"/*) units=share/systemd/user ;; esac
for unit in service timer; do
    install -Dm644 "$here/packaging/dromedary-podcasts.$unit" "$root/$units/dromedary-podcasts.$unit"
done
