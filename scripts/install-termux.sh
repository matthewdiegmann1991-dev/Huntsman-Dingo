#!/data/data/com.termux/files/usr/bin/bash
set -euo pipefail
umask 077

repo='https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo.git'
fail() { printf 'BLOCKED: %s\n' "$*" >&2; exit 2; }
mode=production
expected_tree=''
if (( $# != 0 )); then
  [[ $# == 2 && $1 == --stage-tree && $2 =~ ^[0-9a-f]{40}$ ]] ||
    fail 'Usage: install-termux.sh [--stage-tree <exact 40-character Git tree>]'
  mode=staging
  expected_tree=$2
fi

[[ "$(uname -m)" == aarch64 && "$EUID" != 0 ]] || fail 'Rootless Android AArch64 required'
[[ "${PREFIX:-}" == /data/data/com.termux/files/usr ]] || fail 'Termux prefix required'
for x in git cargo rustc clang pkg-config curl setsid nohup ps sha256sum mktemp install cmp getprop; do
  command -v "$x" >/dev/null || fail "Missing prerequisite: $x"
done
[[ -n "$(getprop ro.build.version.release)" ]] || fail 'Android runtime not detected'
[[ "$(rustc -vV)" == *$'\nhost: aarch64-linux-android\n'* ]] ||
  fail 'Rust toolchain must run natively on AArch64 Android'
pkg-config --exists sqlite3 || fail 'SQLite development files missing; run: pkg install libsqlite'
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"
[[ "$root" -ef "$(git rev-parse --show-toplevel)" ]] || fail 'Installer is outside the workspace'
case "$(git remote get-url origin)" in
  "$repo"|https://github.com/matthewdiegmann1991-dev/Huntsman-Dingo|git@github.com:matthewdiegmann1991-dev/Huntsman-Dingo.git) ;;
  *) fail 'Origin must be canonical Huntsman-Dingo' ;;
esac
head="$(git rev-parse --verify HEAD)"

verify_source() {
  [[ "$(git rev-parse --verify HEAD)" == "$head" ]] || fail 'HEAD changed during installation'
  if [[ "$mode" == staging ]]; then
    [[ "$(git write-tree)" == "$expected_tree" ]] || fail 'Staged source tree differs from requested tree'
    git diff --quiet -- || fail 'Working tree differs from the staged source tree'
    [[ -z "$(git ls-files --others --exclude-standard)" ]] || fail 'Untracked files in the source checkout'
  else
    [[ "$(git symbolic-ref --quiet --short HEAD)" == main ]] || fail 'Checkout canonical main before installing'
    [[ -z "$(git status --porcelain)" ]] || fail 'Repository has uncommitted changes'
    local remote
    remote="$(git ls-remote --exit-code "$repo" refs/heads/main | cut -f1)"
    [[ "$remote" == "$head" ]] || fail 'Local HEAD does not match published GitHub main'
  fi
}

verify_source
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
# Persistent logs and independent heartbeat make long Android builds observable.
progress_dir="$HOME/.local/state/huntsman-dingo/install-logs"
mkdir -p "$progress_dir"
progress_stamp="$(date -u +%Y%m%dT%H%M%SZ)-${BASHPID}"
progress_pid=''
progress_stage=''
progress_started=0
progress_log=''
stop_progress() {
  if [[ -n "$progress_pid" ]]; then
    kill "$progress_pid" 2>/dev/null || :
    wait "$progress_pid" 2>/dev/null || :
    progress_pid=''
  fi
}
interrupt_progress() {
  local code="$1"
  trap - INT TERM HUP
  if [[ -n "$progress_pid" ]]; then
    kill -TERM "$progress_pid" 2>/dev/null || :
    wait "$progress_pid" 2>/dev/null || :
  fi
  printf 'INTERRUPTED stage=%s log=%s\n' "$progress_stage" "$progress_log" >&2
  exit "$code"
}
trap 'interrupt_progress 130' INT
trap 'interrupt_progress 143' TERM
trap 'interrupt_progress 129' HUP
run_cargo_stage() {
  local stage="$1" rc=0 elapsed=0 interval=20 last_report=0
  shift
  progress_stage="$stage"
  progress_started="$SECONDS"
  progress_log="$(mktemp "$progress_dir/$progress_stamp-$stage.XXXXXX.log")"
  printf 'STAGE_START=%s at=%s log=%s\n' "$stage" "$(date -Is)" "$progress_log"
  "$@" >"$progress_log" 2>&1 &
  progress_pid=$!
  # Poll every second so completed builds are not held for a full heartbeat.
  # /proc distinguishes an exited (zombie) child from an active process.
  while kill -0 "$progress_pid" 2>/dev/null; do
    if [[ -r "/proc/$progress_pid/stat" ]]; then
      read -r _ _ child_state _ < "/proc/$progress_pid/stat" || :
      [[ "${child_state:-}" != Z && "${child_state:-}" != X ]] || break
    fi
    elapsed=$((SECONDS - progress_started))
    if (( elapsed - last_report >= interval )); then
      last_report=$elapsed
      printf 'BUILD_ACTIVE stage=%s elapsed_seconds=%s pid=%s log=%s\n' \
        "$stage" "$elapsed" "$progress_pid" "$progress_log"
      tail -n 2 "$progress_log" 2>/dev/null || :
    fi
    sleep 1 &
    wait "$!" || :
  done
  wait "$progress_pid" || rc=$?
  progress_pid=''
  elapsed=$((SECONDS - progress_started))
  printf 'STAGE_END=%s exit=%s elapsed_seconds=%s log=%s\n' \
    "$stage" "$rc" "$elapsed" "$progress_log"
  if (( rc != 0 )); then
    tail -n 60 "$progress_log" >&2 || :
    return "$rc"
  fi
}
run_cargo_stage tests cargo test --workspace --locked
run_cargo_stage release cargo build --workspace --locked --release
verify_source

install_home=$HOME
if [[ "$mode" == staging ]]; then
  install_home="$(mktemp -d "$HOME/huntsman-installer-stage.XXXXXX")"
  printf 'STAGED_HOME=%s\n' "$install_home"
fi
dest="$install_home/.local/bin"
mkdir -p "$dest"
files=(huntsman-dingo manifest-compare hse-node doctor dingo_ui huntsman-service)
for name in "${files[@]}"; do
  src="target/release/$name"
  [[ "$name" != huntsman-service ]] || src=scripts/huntsman-service.sh
  install -m 700 "$src" "$dest/$name"
  cmp -s "$src" "$dest/$name" || fail "Installed bytes differ: $name"
done
"$dest/huntsman-dingo" status >/dev/null

if [[ "$mode" == staging ]]; then
  (cd "$dest"; sha256sum "${files[@]}") > "$install_home/staged-sha256.txt"
  (cd "$dest"; sha256sum -c "$install_home/staged-sha256.txt") >&2
  printf 'STAGED_BASE=%s\nSTAGED_TREE=%s\n' "$head" "$expected_tree" > "$install_home/staged-receipt"
  printf 'STAGED_TREE=%s\nPRODUCTION_INSTALL=NOT_RUN\n' "$expected_tree"
  exit 0
fi

state="$HOME/.local/state/huntsman-dingo"
mkdir -p "$state"
receipt="$(mktemp "$state/.installed-receipt.XXXXXX")"
trap 'rm -f -- "$receipt"' EXIT
(
  printf '%s\n' "$head"
  cd "$dest"
  sha256sum "${files[@]}"
) > "$receipt"
mv -f -- "$receipt" "$state/installed-receipt"
printf '%s\n' "$head" > "$state/installed-github-sha"
printf 'INSTALLED_GITHUB_MAIN=%s\n' "$head"
