#!/data/data/com.termux/files/usr/bin/bash
# Exercise only the verifier's source/receipt guard with disposable inert files.
# No installed executable, network, or native-device acceptance.
set -euo pipefail
umask 077
cd "$(dirname "${BASH_SOURCE[0]}")/.."
tmp="$(mktemp -d)"
trap 'rm -rf -- "$tmp"' EXIT
sed -n '/^verify_install_binding() {/,/^}/p' scripts/verify-termux.sh > "$tmp/guard"
test -s "$tmp/guard"
source "$tmp/guard"
# Keep both calls to the guard, including the one immediately before PASS.
[[ "$(grep -Fc 'verify_install_binding ||' scripts/verify-termux.sh)" == 2 ]]
export HOME="$tmp/home" GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_COUNT=0
root="$tmp/repo"
repo='https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo.git'
mkdir -p "$root" "$HOME/.local/bin" "$HOME/.local/state/huntsman-dingo"
git -C "$root" init -q --template=''
git -C "$root" remote add origin "$repo"
printf 'fixture\n' > "$root/tracked"
git -C "$root" add tracked
git -C "$root" -c user.name=Fixture -c user.email=fixture@example.invalid -c core.hooksPath=/dev/null commit -qm fixture
remote="$(git -C "$root" rev-parse HEAD)"
state="$HOME/.local/state/huntsman-dingo"
receipt="$state/installed-receipt"
for name in huntsman-dingo manifest-compare hse-node doctor dingo_ui huntsman-service; do
  printf 'inert fixture %s\n' "$name" > "$HOME/.local/bin/$name"
  chmod 700 "$HOME/.local/bin/$name"
done
printf '%s\n' "$remote" > "$state/installed-github-sha"
write_receipt() (
  cd "$HOME/.local/bin"
  printf '%s\n' "$remote"
  sha256sum huntsman-dingo manifest-compare hse-node doctor dingo_ui huntsman-service
)
write_receipt > "$receipt"
recorded="$(cat "$receipt")"
verify_install_binding
git -C "$root" config status.showUntrackedFiles no
printf 'hidden\n' > "$root/hidden"
[[ -z "$(git -C "$root" status --porcelain)" ]]
if verify_install_binding; then echo 'BINDING_FAIL hidden untracked accepted'; exit 1; fi
rm -- "$root/hidden"
printf 'mutation\n' >> "$root/tracked"
if verify_install_binding; then echo 'BINDING_FAIL source mutation accepted'; exit 1; fi
git -C "$root" restore -- tracked
printf 'wrong\n' > "$state/installed-github-sha"
if verify_install_binding; then echo 'BINDING_FAIL changed marker accepted'; exit 1; fi
printf '%s\n' "$remote" > "$state/installed-github-sha"
printf 'mutation\n' > "$HOME/.local/bin/doctor"
if verify_install_binding; then echo 'BINDING_FAIL modified artifact accepted'; exit 1; fi
write_receipt > "$receipt"
if verify_install_binding; then echo 'BINDING_FAIL replacement receipt accepted'; exit 1; fi
printf 'inert fixture doctor\n' > "$HOME/.local/bin/doctor"
printf '%s\n' "$recorded" > "$receipt"
chmod 600 "$HOME/.local/bin/doctor"
if verify_install_binding; then echo 'BINDING_FAIL nonexecutable artifact accepted'; exit 1; fi
chmod 700 "$HOME/.local/bin/doctor"
# Inject failure in status inspection without mutating the repository.
git() {
  if [[ "$3" == status ]]; then return 77; fi
  command git "$@"
}
if verify_install_binding; then echo 'BINDING_FAIL inspection failure accepted'; exit 1; fi
unset -f git
verify_install_binding
git -C "$root" remote set-url origin "${repo%.git}"
verify_install_binding
git -C "$root" remote set-url origin git@github.com:matthewdiegmann1991-dev/Huntsman-Dingo.git
verify_install_binding
git -C "$root" remote set-url origin https://example.invalid/other
if verify_install_binding; then echo 'BINDING_FAIL unrelated origin accepted'; exit 1; fi
git -C "$root" remote set-url origin "$repo"
mv "$HOME/.local/bin/doctor" "$tmp/doctor"
ln -s "$tmp/doctor" "$HOME/.local/bin/doctor"
if verify_install_binding; then echo 'BINDING_FAIL symlink accepted'; exit 1; fi
printf 'INSTALL_BINDING_FIXTURE_PASS=13 (synthetic; not native acceptance)\n'

# Offline verification must use an explicit pin, never a remote lookup.
sed -n '/^resolve_expected_revision() {/,/^}/p' scripts/verify-termux.sh > "$tmp/revision"
[[ -s "$tmp/revision" ]] || { echo 'FAIL: offline revision resolver missing'; exit 1; }
source "$tmp/revision"
git() {
  if [[ "$1" == ls-remote ]]; then
    printf 'network\n' >> "$tmp/network"
    printf '%s\trefs/heads/main\n' "$remote"
  else
    command git "$@"
  fi
}
unset HUNTSMAN_EXPECTED_SHA
if resolve_expected_revision offline; then echo 'FAIL: absent offline pin accepted'; exit 1; fi
export HUNTSMAN_EXPECTED_SHA=invalid
if resolve_expected_revision offline; then echo 'FAIL: malformed offline pin accepted'; exit 1; fi
export HUNTSMAN_EXPECTED_SHA="$remote"
[[ "$(resolve_expected_revision offline)" == "$remote" ]]
[[ ! -e "$tmp/network" ]] || { echo 'FAIL: offline lookup contacted remote'; exit 1; }
[[ "$(resolve_expected_revision online)" == "$remote" ]]
[[ "$(wc -l < "$tmp/network")" == 1 ]]
if resolve_expected_revision invalid; then echo 'FAIL: unsupported mode accepted'; exit 1; fi
unset -f git
unset HUNTSMAN_EXPECTED_SHA
echo 'OFFLINE_REVISION_FIXTURE_PASS (synthetic transport; no native claim)'
