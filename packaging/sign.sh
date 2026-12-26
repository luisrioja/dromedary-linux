#!/bin/bash
# Signs a version that GitHub has built, and publishes it: packaging/sign.sh 1.1.0
# The key never leaves this computer: releases wait as drafts until this has run.
set -euo pipefail

version=${1:?usage: $0 VERSION} && version=${version#v}
repo=luisrioja/dromedary-linux
here=$(dirname "$(readlink -f "$0")")
key=$(gpg --show-keys --with-colons "$here/dromedary.asc" | awk -F: '$1 == "fpr" { print $10; exit }')
folder=$(mktemp -d)
trap 'rm -rf "$folder"' EXIT

gh release download "v$version" --repo "$repo" --dir "$folder"
cd "$folder"
packages=(*.pkg.tar.zst)
for package in "${packages[@]}"; do
    # What's about to be signed must be this version, and nothing that runs by itself when installed.
    [[ $package == dromedary-"$version"-* ]] || { echo "Unexpected package: $package" >&2; exit 1; }
    [[ $(bsdtar -xOf "$package" .PKGINFO | sed -n 's/^pkgname = //p') == dromedary ]] || { echo "$package isn't dromedary" >&2; exit 1; }
    if bsdtar -tf "$package" | grep -qx .INSTALL; then echo "$package has an install script" >&2; exit 1; fi
done

rm -f ./*.sig
for file in "${packages[@]}" dromedary.db dromedary.files; do
    gpg --local-user "$key!" --detach-sign "$file"
    gpg --verify "$file.sig" "$file" 2>/dev/null
done
gh release upload "v$version" --repo "$repo" --clobber ./*.sig
gh release edit "v$version" --repo "$repo" --draft=false --latest
echo "Signed and published: https://github.com/$repo/releases/tag/v$version"
