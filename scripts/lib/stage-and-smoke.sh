#!/usr/bin/env bash
# Run on either Linux CI or Android. Never use a production destination.
set -Eeuo pipefail
umask 077
head=$1
release_dir=$2
run=$3
port=$4
[[ $head =~ ^[a-f0-9]{40}$ && $run == /* && $release_dir == /* ]]
expected_tree=$(git rev-parse "$head^{tree}")
verify_source() {
  local status actual
  actual=$(git rev-parse HEAD) || return 1
  status=$(git status --porcelain --untracked-files=all) || return 1
  [[ $actual == "$head" && -z $status ]]
}
fail() { printf 'FAIL: %s\n' "$*" >&2; exit 1; }
verify_source
# The deployer exits after staging. Its own rollback trap runs in this child.
(
  export HOME="$run"
  mode=staging
  source scripts/lib/deploy-release.sh
) | tee "$run/install.log"
staged=$(sed -n 's/^STAGED_HOME=//p' "$run/install.log")
[[ $staged == "$run"/huntsman-installer-stage.* && -d $staged && ! -L $staged ]]
printf 'STAGED_BASE=%s\nSTAGED_TREE=%s\n' "$head" "$expected_tree" | cmp - "$staged/staged-receipt"
verify_stage() {
  local name src dest
  for name in huntsman-dingo manifest-compare hse-node doctor dingo_ui huntsman-service; do
    dest="$staged/.local/bin/$name"
    src="$release_dir/$name"
    if [[ $name == huntsman-service ]]; then src=scripts/huntsman-service.sh; fi
    [[ -f $dest && -x $dest && ! -L $dest ]] || fail "Invalid staged file $name"
    cmp "$src" "$dest"
  done
  (cd "$staged/.local/bin"; sha256sum -c "$staged/staged-sha256.txt")
}
verify_stage
HOME="$staged" bash scripts/lib/smoke-dashboard.sh "$port"
verify_stage
verify_source
printf 'STAGED_SERVICE_PASS=%s\n' "$head"
