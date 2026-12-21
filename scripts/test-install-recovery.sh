#!/data/data/com.termux/files/usr/bin/bash
# Exercise the install transaction with local fixtures and injected failures.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
tmp="$(mktemp -d)"
trap 'rm -rf -- "$tmp"' EXIT
export HOME="$tmp/home"
mkdir -p "$HOME" "$tmp/scripts" "$tmp/target/release"
cp scripts/huntsman-service.sh "$tmp/scripts/"
# Execute just the deployment phase. All files are confined to the fixture.
sed -n '/^install_home=/,$p' scripts/install-termux.sh > "$tmp/deploy"
test -s "$tmp/deploy"
cd "$tmp"
dest="$HOME/.local/bin"
state="$HOME/.local/state/huntsman-dingo"
deploy() (
  set -e
  mode=production
  head="$1"
  fail() { echo "$*" >&2; exit 2; }
  cargo() { :; }
  verify_source() { :; }
  mv() {
    if [[ "${!#}" == "$dest/${inject:-none}" && "$*" != *'/old/'* ]]; then return 77; fi
    if [[ "${!#}" == "$state/${inject:-none}" ]]; then return 77; fi
    command mv "$@"
  }
  source ./deploy > "$tmp/deployment.log"
)
fixture() {
  for name in huntsman-dingo manifest-compare hse-node doctor dingo_ui; do
    printf '#!%s\n# %s\nexit 0\n' "$BASH" "$1" > "target/release/$name"
  done
}
fixture first
deploy first
cp "$state/installed-receipt" original
fixture second
for inject in hse-node installed-github-sha; do
  set +e
  deploy second
  rc=$?
  set -e
  if [[ "$inject" == hse-node ]]; then [[ "$rc" == 77 ]]; else [[ "$rc" == 2 ]]; fi
  cmp original "$state/installed-receipt"
  [[ "$(cat "$state/installed-github-sha")" == first ]]
  (cd "$dest"; tail -n +2 "$tmp/original" | sha256sum -c -)
done
unset inject
deploy second
[[ "$(head -n1 "$state/installed-receipt")" == second ]]
[[ "$dest/huntsman" -ef "$dest/huntsman-service" ]]
echo INSTALL_RECOVERY_PASS
