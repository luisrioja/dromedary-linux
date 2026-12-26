#!/bin/sh
# Turns a folder with a package into a pacman repository called "dromedary": repository.sh FOLDER
set -eu
cd "$1"
repo-add -q dromedary.db.tar.gz ./*.pkg.tar.zst
# repo-add leaves links, and a release can only hold files.
for name in db files; do
    rm "dromedary.$name"
    mv "dromedary.$name.tar.gz" "dromedary.$name"
done
rm -f dromedary.*.old
ls -l
