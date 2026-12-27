#!/usr/bin/env bash
# Host fixture: real Git repositories/worktrees, stubbed Cargo/native runner.
# This verifies orchestration only, never physical Android acceptance.
set -Eeuo pipefail
umask 077
script="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)/repair-atomic-provenance-lockfile.sh"
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
export HOME="$tmp/home"
export FIXTURE_LOG="$tmp/calls.log"
mkdir -p "$HOME" "$tmp/bin"
git init -q --bare "$tmp/remote"
git init -q "$tmp/seed"
git -C "$tmp/seed" config user.name Fixture
git -C "$tmp/seed" config user.email fixture@example.invalid
mkdir -p "$tmp/seed/scripts"
cat > "$tmp/seed/Cargo.lock" <<'LOCK'
[[package]]
name = "rustix"
version = "1.1.7"
LOCK
cat > "$tmp/seed/scripts/run-native-candidate.sh" <<'RUN'
#!/usr/bin/env bash
set -eu
[[ "$1" == "$(git rev-parse HEAD)" ]]
printf 'RUNNER %s\n' "$1" >> "$FIXTURE_LOG"
[[ "${FIXTURE_FAIL:-0}" != 1 ]]
RUN
cat > "$tmp/seed/scripts/check-provenance-publication-race.sh" <<'PROBE'
#!/usr/bin/env bash
set -eu
[[ "$1" == "$(git rev-parse HEAD)" ]]
[[ "$2" == "$CARGO_TARGET_DIR/aarch64-linux-android/release/provenance-audit" ]]
printf 'PROBE %s\n' "$1" >> "$FIXTURE_LOG"
[[ "${FIXTURE_PROBE_FAIL:-0}" != 1 ]]
PROBE
git -C "$tmp/seed" add -- .
git -C "$tmp/seed" commit -qm fixture
sha=$(git -C "$tmp/seed" rev-parse HEAD)
branch=fix/android-publication-verified-lock-20261227
git -C "$tmp/seed" push -q "$tmp/remote" "HEAD:refs/heads/$branch" "HEAD:refs/heads/fix/android-atomic-provenance-publication-20261227"
git clone -q --branch "$branch" "$tmp/remote" "$HOME/Huntsman-Dingo"
printf '# uncommitted original edit\n' >> "$HOME/Huntsman-Dingo/Cargo.lock"
printf 'untracked original evidence\n' > "$HOME/Huntsman-Dingo/evidence.txt"
original_status="$(git -C "$HOME/Huntsman-Dingo" status --porcelain --untracked-files=all)"
original_hashes="$(sha256sum "$HOME/Huntsman-Dingo/Cargo.lock" "$HOME/Huntsman-Dingo/evidence.txt")"
cat > "$tmp/bin/cargo" <<'CARGO'
#!/usr/bin/env bash
set -eu
printf 'CARGO %s\n' "$*" >> "$FIXTURE_LOG"
case "$*" in
  'metadata --locked --format-version 1')
    [[ "${FIXTURE_LOCK_FAIL:-0}" != 1 ]] || exit 99
    if [[ "${FIXTURE_DRIFT:-0}" == 1 ]]; then printf '# drift\n' >> Cargo.lock; fi
    ;;
  'metadata --format-version 1') printf '# repaired\n' >> Cargo.lock ;;
  'run --locked -p xtask -- gate full') : ;;
  *) exit 99 ;;
esac
CARGO
# The local fixture has no external network. Report the canonical origin to the
# wrapper only, delegating all actual Git operations to the real local Git binary.
export FIXTURE_REAL_GIT="$(command -v git)"
cat > "$tmp/bin/git" <<'GIT'
#!/usr/bin/env bash
set -eu
if [[ "$*" == 'remote get-url origin' ]]; then
  if [[ "${FIXTURE_ORIGIN_FAIL:-0}" == 1 ]]; then printf 'https://example.invalid/wrong.git\n'
  else printf 'https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo.git\n'; fi
else
  exec "$FIXTURE_REAL_GIT" "$@"
fi
GIT
chmod 700 "$tmp/bin/cargo" "$tmp/bin/git"
export PATH="$tmp/bin:$PATH"
fail(){ echo "FAIL: $*" >&2; exit 1; }
run(){ bash "$script" "$@" > "$tmp/output" 2>&1; }
: > "$FIXTURE_LOG"
if ! run; then cat "$tmp/output" >&2; fail 'default must use the current verified candidate'; fi
grep -Fxq "RUNNER $sha" "$FIXTURE_LOG" || fail 'candidate runner received wrong revision'
grep -Fxq "PROBE $sha" "$FIXTURE_LOG" || fail 'publication probe received wrong revision'
grep -Fxq 'CARGO metadata --locked --format-version 1' "$FIXTURE_LOG" || fail 'locked dependency validation missing'
! grep -q 'generate-lockfile\|CARGO metadata --format-version 1' "$FIXTURE_LOG" || fail 'strict mode attempted to regenerate lock'
grep -Fq 'NATIVE_BUILD_GATE_PASS=' "$tmp/output" || fail 'explicit build receipt missing'
echo 'PASS default pin and unchanged lock'
: > "$FIXTURE_LOG"
if run 0000000000000000000000000000000000000000 "$branch"; then fail 'mismatched revision accepted'; fi
[[ ! -s "$FIXTURE_LOG" ]] || fail 'ran cargo on mismatched revision'
echo 'PASS mismatched revision fails before build'
: > "$FIXTURE_LOG"
if FIXTURE_ORIGIN_FAIL=1 run "$sha" "$branch"; then fail 'unexpected origin accepted'; fi
[[ ! -s "$FIXTURE_LOG" ]] || fail 'ran cargo on unexpected origin'
echo 'PASS wrong origin rejected'
: > "$FIXTURE_LOG"
if FIXTURE_LOCK_FAIL=1 run "$sha" "$branch"; then fail 'invalid lock accepted'; fi
! grep -q 'RUNNER\|generate-lockfile\|CARGO metadata --format-version 1' "$FIXTURE_LOG" || fail 'strict lock failure did not stop'
echo 'PASS invalid lock fails closed'
: > "$FIXTURE_LOG"
if FIXTURE_DRIFT=1 run "$sha" "$branch"; then fail 'lock mutation accepted'; fi
! grep -q 'RUNNER ' "$FIXTURE_LOG" || fail 'ran native gate after lock mutation'
echo 'PASS strict lock mutation rejected'
: > "$FIXTURE_LOG"
if FIXTURE_FAIL=1 run "$sha" "$branch"; then fail 'runner failure reported as success'; fi
! grep -Fq 'NATIVE_BUILD_GATE_PASS=' "$tmp/output" || fail 'false successful receipt'
echo 'PASS runner failure propagated'
: > "$FIXTURE_LOG"
if FIXTURE_PROBE_FAIL=1 run "$sha" "$branch"; then fail 'publication probe failure reported as success'; fi
grep -Fxq "RUNNER $sha" "$FIXTURE_LOG" || fail 'publication probe ran without native build'
grep -Fxq "PROBE $sha" "$FIXTURE_LOG" || fail 'publication probe was not invoked'
! grep -Fq 'NATIVE_BUILD_GATE_PASS=' "$tmp/output" || fail 'false successful receipt after probe failure'
echo 'PASS publication probe failure propagated'
: > "$FIXTURE_LOG"
if ! run "$sha" "$branch" --repair-lock; then cat "$tmp/output" >&2; fail 'explicit repair mode failed'; fi
grep -Fxq 'CARGO metadata --format-version 1' "$FIXTURE_LOG" || fail 'repair resolution not requested'
! grep -q 'generate-lockfile\|RUNNER \|PROBE ' "$FIXTURE_LOG" || fail 'repair mode used full regeneration or clean candidate runner'
grep -Fq 'REPAIRED_LOCK_UNCOMMITTED' "$tmp/output" || fail 'repair limitation not reported'
[[ "$(git -C "$HOME/Huntsman-Dingo" rev-parse HEAD)" == "$sha" ]] || fail 'original checkout moved'
[[ "$(git -C "$HOME/Huntsman-Dingo" status --porcelain --untracked-files=all)" == "$original_status" ]] || fail 'original checkout status changed'
[[ "$(sha256sum "$HOME/Huntsman-Dingo/Cargo.lock" "$HOME/Huntsman-Dingo/evidence.txt")" == "$original_hashes" ]] || fail 'original checkout bytes changed'
echo 'PASS explicitly opted-in repair and original checkout preservation'
