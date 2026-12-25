#!/bin/sh
# Writes what goes to the AUR for a published version: prepare.sh VERSION FOLDER [--build]
# With --build it also leaves the finished package there, ready for `pacman -U`.
# makepkg refuses to run as root, so as root (in CI) it runs as "nobody".
set -eu
version=$1 folder=$2
here=$(dirname "$(readlink -f "$0")")
mkdir -p "$folder"
folder=$(readlink -f "$folder")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

url=$(sed -n "s/^url='\(.*\)'/\1/p" "$here/PKGBUILD")
curl -fsSL --retry 5 -o "$work/source.tar.gz" "${DROMEDARY_SOURCE:-$url/archive/refs/tags/v$version.tar.gz}"
sum=$(sha256sum "$work/source.tar.gz" | cut -d' ' -f1)
sed -e "s/^pkgver=.*/pkgver=$version/" -e "s/^sha256sums=.*/sha256sums=($sum)/" -e '/^# The release workflow/d' \
    "$here/PKGBUILD" > "$work/PKGBUILD"
cp "$here/LICENSE" "$work/"
mv "$work/source.tar.gz" "$work/dromedary-$version.tar.gz"

run() {
    if [ "$(id -u)" = 0 ]; then
        chown -R nobody "$work"
        (cd "$work" && setpriv --reuid=nobody --clear-groups env HOME="$work" "$@")
    else
        (cd "$work" && "$@")
    fi
}
run makepkg --printsrcinfo > "$folder/.SRCINFO"
if [ "${3:-}" = --build ]; then
    run makepkg ${MAKEPKG_FLAGS:-}
    cp "$work"/*.pkg.tar.* "$folder/"
fi
cp "$work/PKGBUILD" "$work/LICENSE" "$folder/"
echo "Ready in $folder: $(grep -c . "$folder/.SRCINFO") lines of .SRCINFO, sha256 $sum"
