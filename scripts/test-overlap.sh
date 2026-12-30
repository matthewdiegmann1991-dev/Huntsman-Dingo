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
cp result baseline
[[ $(grep -c '^shared ' result) == 3 ]]
grep -Fq 'common\ file refs/pull/one/head refs/pull/two/head' result
[[ ! -e injected ]]
bash "$script" main one one > result
! grep -q '^shared ' result || exit 1
if bash "$script" main one missing > result 2>/dev/null; then exit 1; fi
[[ ! -s result ]]
# A local replace ref must not change attribution under the original commit SHA.
replacement=$(git commit-tree main^{tree} -p main -m replacement)
git replace one "$replacement"
bash "$script" > replaced-report
cmp baseline replaced-report
git replace -d one >/dev/null
mkdir nested
git config diff.relative true
(cd nested && bash "$script") > nested-report
cmp baseline nested-report
git clone -q --depth=1 --no-local . shallow
if (cd shallow && bash "$script" HEAD HEAD) > partial 2>/dev/null; then exit 1; fi
[[ ! -s partial ]]
echo 'PASS overlap fixtures'
