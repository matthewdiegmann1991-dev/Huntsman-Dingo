#!/data/data/com.termux/files/usr/bin/bash
# Synthetic regression for the isolated deployment phase; no real build or installation.
set -euo pipefail
umask 077
cd "$(dirname "${BASH_SOURCE[0]}")/.."
tmp="$(mktemp -d)"
trap 'rm -rf -- "$tmp"' EXIT
release_dir="$tmp/build cache/aarch64-linux-android/release"
mkdir -p "$tmp/scripts" "$tmp/target/release" "$release_dir"
cp scripts/huntsman-service.sh "$tmp/scripts/"
sed -n '/^install_home=/,$p' scripts/install-termux.sh > "$tmp/deploy"
test -s "$tmp/deploy"
# Verify the exact source-inspection function without running the installer,
# contacting GitHub, or building an application.
sed -n '/^verify_source() {/,/^}/p' scripts/install-termux.sh > "$tmp/source-check"
test -s "$tmp/source-check"
source_check() (
  set -euo pipefail
  mode="$1"
  fault="$2"
  head=fixture-head
  expected_tree=fixture-tree
  repo=fixture-remote
  fail() { printf '%s\n' "$*" >&2; exit 2; }
  git() {
    case "$1" in
      rev-parse) printf '%s\n' "$head" ;;
      write-tree) printf '%s\n' "$expected_tree" ;;
      diff) return 0 ;;
      symbolic-ref) printf '%s\n' main ;;
      ls-files)
        case "$fault" in
          listing-error) return 77 ;;
          dirty) printf '%s\n' untracked ;;
        esac ;;
      status)
        case "$fault" in
          status-error) return 77 ;;
          dirty) printf '%s\n' '?? untracked' ;;
          hidden-untracked)
            if [[ "$*" == *--untracked-files=all* ]]; then
              printf '%s\n' '?? untracked'
            fi ;;
        esac ;;
      ls-remote) printf '%s\trefs/heads/main\n' "$head" ;;
      *) return 77 ;;
    esac
  }
  source "$tmp/source-check"
  verify_source
)
for case_spec in 'production clean 0' 'staging clean 0' \
  'production status-error 2' 'staging listing-error 2' \
  'production dirty 2' 'staging dirty 2' 'production hidden-untracked 2'; do
  read -r check_mode fault expected_rc <<< "$case_spec"
  set +e
  source_check "$check_mode" "$fault" > "$tmp/source-check.log" 2>&1
  rc=$?
  set -e
  [[ "$rc" == "$expected_rc" ]] || {
    printf 'SOURCE_CHECK_FAIL mode=%s fault=%s expected=%s actual=%s\n' \
      "$check_mode" "$fault" "$expected_rc" "$rc" >&2
    cat "$tmp/source-check.log" >&2
    exit 1
  }
done
printf 'SOURCE_CHECK_FIXTURE_PASS\n'
cd "$tmp"
export HOME="$tmp/home"
mkdir "$HOME"
dest="$HOME/.local/bin"
state="$HOME/.local/state/huntsman-dingo"

deploy() (
  set -e
  mode="$1"
  head="$2"
  expected_tree="synthetic-tree"
  fail() { printf '%s\n' "$*" >&2; exit 2; }
  verify_source() { :; }
  mv() {
    # Fail only a forward replacement, not a restoration from the backup.
    if [[ "${!#}" == "${inject:-}" && "$*" != *'/old/'* ]]; then return 77; fi
    command mv "$@"
  }
  install() {
    if [[ "${!#}" == */"${inject_install:-never}" ]]; then return 77; fi
    command install "$@"
  }
  source ./deploy
)

fixture() {
  local name
  for name in huntsman-dingo manifest-compare hse-node doctor dingo_ui; do
    printf '#!%s\n# %s\nexit 0\n' "$BASH" "$1" > "$release_dir/$name"
    chmod 700 "$release_dir/$name"
    # Deliberately stale output at the old implicit path.
    printf '#!%s\n# obsolete\nexit 0\n' "$BASH" > "target/release/$name"
    chmod 700 "target/release/$name"
  done
}

assert_original() {
  cmp "$tmp/original-receipt" "$state/installed-receipt"
  cmp "$tmp/original-sha" "$state/installed-github-sha"
  (cd "$dest"; tail -n +2 "$tmp/original-receipt" | sha256sum -c -)
}

fixture first
deploy production first >/dev/null
cmp "$release_dir/huntsman-dingo" "$dest/huntsman-dingo"
cp "$state/installed-receipt" "$tmp/original-receipt"
cp "$state/installed-github-sha" "$tmp/original-sha"

# Reject a lock path that is not a regular file without opening its target.
lock="$dest/.huntsman-install.lock"
printf 'lock target must remain unchanged\n' > "$tmp/lock-target"
cp "$tmp/lock-target" "$tmp/lock-expected"
rm -- "$lock"
ln -s "$tmp/lock-target" "$lock"
set +e
deploy production first > "$tmp/deployment.log" 2>&1
rc=$?
set -e
cmp "$tmp/lock-expected" "$tmp/lock-target" || {
  echo 'INSTALL_LOCK_TARGET_CHANGED' >&2
  exit 1
}
[[ "$rc" == 2 && -L "$lock" ]] || { cat "$tmp/deployment.log"; exit 1; }
assert_original
rm -- "$lock"
mkdir "$lock"
set +e
deploy production first > "$tmp/deployment.log" 2>&1
rc=$?
set -e
[[ "$rc" == 2 && -d "$lock" ]] || { cat "$tmp/deployment.log"; exit 1; }
assert_original
rmdir "$lock"
printf 'existing lock contents\n' > "$lock"
cp "$lock" "$tmp/regular-lock-expected"
deploy production first >/dev/null
cmp "$tmp/regular-lock-expected" "$lock"
assert_original
printf 'INSTALL_LOCK_FIXTURE_PASS\n'

fixture second

# A copy failure used to leave earlier destination binaries replaced.
inject_install=hse-node
set +e
deploy production second > "$tmp/deployment.log" 2>&1
rc=$?
set -e
unset inject_install
[[ "$rc" == 77 ]] || { cat "$tmp/deployment.log"; exit 1; }
assert_original

for inject in "$dest/hse-node" "$state/installed-github-sha"; do
  set +e
  deploy production second > "$tmp/deployment.log" 2>&1
  rc=$?
  set -e
  [[ "$rc" == 77 ]] || { cat "$tmp/deployment.log"; exit 1; }
  assert_original
done
unset inject

# Missing build output must fail before replacing any prior installation.
mv -- "$release_dir/doctor" "$release_dir/doctor.saved"
set +e
deploy production second > "$tmp/deployment.log" 2>&1
rc=$?
set -e
[[ "$rc" != 0 ]] || exit 1
mv -- "$release_dir/doctor.saved" "$release_dir/doctor"
assert_original

# Staging must not alter the production installation or receipts.
deploy staging second > "$tmp/staging.log"
staged="$(sed -n 's/^STAGED_HOME=//p' "$tmp/staging.log")"
[[ -d "$staged/.local/bin" ]]
(cd "$staged/.local/bin"; sha256sum -c "$staged/staged-sha256.txt")
assert_original

# A subsequent successful production replacement advances both receipts.
deploy production second >/dev/null
cmp "$release_dir/huntsman-dingo" "$dest/huntsman-dingo"
[[ "$(head -n 1 "$state/installed-receipt")" == second ]]
[[ "$(cat "$state/installed-github-sha")" == second ]]
(cd "$dest"; tail -n +2 "$state/installed-receipt" | sha256sum -c -)
# A failure during a first installation must leave no published binaries or receipts.
export HOME="$tmp/fresh-home"
mkdir "$HOME"
dest="$HOME/.local/bin"
state="$HOME/.local/state/huntsman-dingo"
inject="$dest/hse-node"
set +e
deploy production first > "$tmp/deployment.log" 2>&1
rc=$?
set -e
[[ "$rc" == 77 ]] || { cat "$tmp/deployment.log"; exit 1; }
for name in huntsman-dingo manifest-compare hse-node doctor dingo_ui huntsman-service; do
  [[ ! -e "$dest/$name" && ! -L "$dest/$name" ]]
done
[[ ! -e "$state/installed-receipt" && ! -e "$state/installed-github-sha" ]]
printf 'INSTALL_RECOVERY_FIXTURE_PASS\n'
