#!/data/data/com.termux/files/usr/bin/bash
# Opt-in, exact-state recovery of one audited local Rust edit.
set -Eeuo pipefail
export TZ=Australia/Brisbane LC_ALL=C GIT_TERMINAL_PROMPT=0
umask 077
fail() { printf 'BLOCKED: %s\n' "$*" >&2; exit 77; }
repo="$HOME/Huntsman-Dingo"
root="$HOME/.local/state/huntsman-dingo/recovery"
file="crates/huntsman-dingo/src/main.rs"
expected="aa43d3a62590bfb387f50196ec6676bc76b17ad4"
mkdir -p "$root"
exec 9>"$root/.recovery.lock"
flock -n 9 || fail 'Recovery lock occupied'
[[ -d "$repo/.git" ]] || fail 'Checkout missing'
cd "$repo"
[[ "$(git rev-parse HEAD)" == "$expected" ]] || fail 'Audited HEAD changed'
[[ "$(git symbolic-ref --quiet --short HEAD)" == main ]] || fail 'Not on main'
[[ "$(git remote get-url origin)" == https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo.git ]] || fail 'Unexpected origin'
[[ "$(git status --porcelain=v1 --untracked-files=all)" == " M $file" ]] || fail 'Checkout differs from audited single-file change'
[[ -f "$file" && ! -L "$file" ]] || fail 'Modified file is not regular'
run="$(mktemp -d "$root/reconcile-XXXXXXXX")"
mkdir -m 700 "$run/backup"
git diff --binary -- "$file" > "$run/main.patch"
[[ -s "$run/main.patch" ]] || fail 'Expected patch is empty'
cp -p -- "$file" "$run/backup/main.rs"
cmp -s -- "$file" "$run/backup/main.rs" || fail 'Backup byte comparison failed'
sha256sum "$run/backup/main.rs" > "$run/backup.sha256"
# Compare hashes directly; original and backup have different path names.
original_sha="$(sha256sum "$file" | cut -d' ' -f1)"
backup_sha="$(sha256sum "$run/backup/main.rs" | cut -d' ' -f1)"
[[ "$original_sha" == "$backup_sha" ]] || fail 'Backup SHA-256 mismatch'
[[ "$(git rev-parse HEAD)" == "$expected" && "$(git status --porcelain=v1 --untracked-files=all)" == " M $file" ]] || fail 'Checkout changed during preservation'
printf 'PRESERVATION_PASS sha256=%s backup=%s\n' "$backup_sha" "$run/backup/main.rs"
git restore --worktree -- "$file"
[[ -z "$(git status --porcelain=v1 --untracked-files=all)" ]] || fail 'Checkout remains dirty; backup preserved'
printf 'RECONCILIATION_PASS\n'
git fetch --no-tags origin main
git merge --ff-only origin/main || fail 'Fast-forward refused; backup preserved'
[[ -z "$(git status --porcelain=v1 --untracked-files=all)" ]] || fail 'Checkout dirty after update'
head="$(git rev-parse HEAD)"
remote="$(git ls-remote --exit-code origin refs/heads/main | cut -f1)"
[[ "$head" == "$remote" ]] || fail 'Published main moved; retry'
printf 'STAGE_1_RECONCILIATION_PASS\nHEAD=%s\nBACKUP=%s\nPATCH=%s\nNEXT=bash scripts/bootstrap-termux.sh\n' "$head" "$run/backup/main.rs" "$run/main.patch"
