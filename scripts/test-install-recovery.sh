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
