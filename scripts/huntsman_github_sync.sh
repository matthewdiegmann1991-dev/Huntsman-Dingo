#!/data/data/com.termux/files/usr/bin/sh
set -eu
cd "$(dirname "$0")/.."
repo=https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo.git
[ "$(git remote get-url origin)" = "$repo" ] || exit 2
[ "$(git branch --show-current)" = main ] || exit 3
[ -z "$(git status --porcelain)" ] || exit 4
git fetch --no-tags origin refs/heads/main
git merge --ff-only FETCH_HEAD
[ "$(git rev-parse HEAD)" = "$(git rev-parse FETCH_HEAD)" ]
git rev-parse HEAD
