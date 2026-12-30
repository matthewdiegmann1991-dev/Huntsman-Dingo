#!/usr/bin/env bash
# bash scripts/check-overlap.sh [base [candidate ...]]
# Defaults to main and locally cached refs/pull/*/head. No fetch or checkout.
# Shared paths indicate review scope only. Exit 0 on complete scan, nonzero on error.
set -euo pipefail
umask 077
export GIT_NO_LAZY_FETCH=1 GIT_TERMINAL_PROMPT=0
# Keep reported commit IDs bound to their actual objects, not local replace refs.
export GIT_NO_REPLACE_OBJECTS=1
die() { printf '%s\n' "$*" >&2; exit 2; }
resolve() { git rev-parse --verify --end-of-options "$1^{commit}" || die "Invalid revision"; }
[[ $(git rev-parse --is-shallow-repository) == false ]] || die "Full history required"
base=$(resolve "${1-main}")
if (( $# )); then shift; fi
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
if (( ! $# )); then
    git for-each-ref --format='%(refname)' 'refs/pull/*/head' > "$tmp/refs"
    mapfile -t refs < "$tmp/refs"
    set -- "${refs[@]}"
fi
(( $# )) || die 'No cached pull refs. Specify local candidate revisions.'
printf 'base %s\n' "$base" > "$tmp/report"
declare -A owners=() seen=()
for ref in "$@"; do
    git check-ref-format "refs/check/$ref" || die "Use a ref name or SHA"
    tip=$(resolve "$ref")
    [[ -z ${seen["$tip"]-} ]] || continue
    seen["$tip"]=1
    ancestor=$(git merge-base --all "$base" "$tip") || die 'Missing common history'
    [[ $ancestor != *$'\n'* ]] || die 'Multiple merge bases'
    git diff --no-relative --ignore-submodules=none --no-ext-diff --no-renames --name-only -z "$ancestor" "$tip" -- > "$tmp/files" || die 'Diff failed'
    printf 'candidate %q %s\n' "$ref" "$tip" >> "$tmp/report"
    printf -v label '%q' "$ref"
    while IFS= read -r -d '' path; do
        printf -v key '%q' "$path"
        owners["$key"]="${owners["$key"]-} $label"
    done < "$tmp/files"
done
for key in "${!owners[@]}"; do
    list=${owners["$key"]# }
    [[ $list == *' '* ]] || continue
    printf 'shared %s %s\n' "$key" "$list"
done | LC_ALL=C sort >> "$tmp/report"
cat "$tmp/report"
