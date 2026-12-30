#!/usr/bin/env bash
set -euo pipefail
script=$(cd "$(dirname "$0")" && pwd)/check-overlap.sh
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
cd "$tmp"
git init -q -b main
git config user.email test@example.invalid
git config user.name Test
git commit -qm base --allow-empty
for branch in one two; do
    git checkout -qb "$branch" main
    touch "$branch" 'common file' $'new\nline' '$(touch injected)'
    git add .
    git commit -qm "$branch"
    git update-ref "refs/pull/$branch/head" HEAD
done
bash "$script" > result
[[ $(grep -c '^shared ' result) == 3 ]]
grep -Fq 'common\ file refs/pull/one/head refs/pull/two/head' result
[[ ! -e injected ]]
bash "$script" main one one > result
! grep -q '^shared ' result || exit 1
if bash "$script" main one missing > result 2>/dev/null; then exit 1; fi
[[ ! -s result ]]
echo 'PASS overlap fixtures'
