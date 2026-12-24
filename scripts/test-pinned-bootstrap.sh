#!/data/data/com.termux/files/usr/bin/bash
# Offline bootstrap integrity regression; does not install or modify application state.
set -Eeuo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
bash -n scripts/first-install-termux.sh
commit="$(sed -n "s/^bootstrap_commit='\([0-9a-f]*\)'$/\1/p" scripts/first-install-termux.sh)"
blob="$(sed -n "s/^bootstrap_blob='\([0-9a-f]*\)'$/\1/p" scripts/first-install-termux.sh)"
[[ "$commit" =~ ^[0-9a-f]{40}$ && "$blob" =~ ^[0-9a-f]{40}$ ]]
actual="$(git rev-parse "$commit:scripts/bootstrap-termux.sh")"
[[ "$actual" == "$blob" ]] || { echo 'PINNED_BLOB_FAIL' >&2; exit 1; }
tmp="$(mktemp)"
trap 'rm -f -- "$tmp"' EXIT
git show "$commit:scripts/bootstrap-termux.sh" > "$tmp"
[[ "$(git hash-object -- "$tmp")" == "$blob" ]]
bash -n "$tmp"
printf '\n#tampered\n' >> "$tmp"
[[ "$(git hash-object -- "$tmp")" != "$blob" ]] || { echo 'TAMPER_TEST_FAIL' >&2; exit 1; }
echo 'PINNED_BOOTSTRAP_FIXTURE_PASS'
