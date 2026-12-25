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
for x in git cargo rustc clang pkg-config curl setsid nohup ps sha256sum mktemp install cmp getprop flock; do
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
  local current status remote
  current="$(git rev-parse --verify HEAD)" || fail 'Unable to resolve source HEAD'
  [[ "$current" == "$head" ]] || fail 'HEAD changed during installation'
  if [[ "$mode" == staging ]]; then
    current="$(git write-tree)" || fail 'Unable to resolve staged source tree'
    [[ "$current" == "$expected_tree" ]] || fail 'Staged source tree differs from requested tree'
    git diff --quiet -- || fail 'Working tree differs from the staged source tree'
    status="$(git ls-files --others --exclude-standard)" || fail 'Unable to inspect untracked source files'
    [[ -z "$status" ]] || fail 'Untracked files in the source checkout'
  else
    current="$(git symbolic-ref --quiet --short HEAD)" || fail 'Unable to resolve source branch'
    [[ "$current" == main ]] || fail 'Checkout canonical main before installing'
    status="$(git status --porcelain --untracked-files=all)" || fail 'Unable to inspect source status'
    [[ -z "$status" ]] || fail 'Repository has uncommitted changes'
    remote="$(git ls-remote --exit-code "$repo" refs/heads/main | cut -f1)" ||
      fail 'Unable to verify published GitHub main'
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
# Bind the Cargo invocation and installation source to the same native output path.
native_target=aarch64-linux-android
target_dir="${CARGO_TARGET_DIR:-$root/target}"
mkdir -p -- "$target_dir" || fail 'Unable to create Cargo target directory'
target_dir="$(CDPATH= cd -- "$target_dir" && pwd -P)" ||
  fail 'Unable to resolve Cargo target directory'
export CARGO_TARGET_DIR="$target_dir"
release_dir="$target_dir/$native_target/release"
cargo_target=(--target "$native_target" --target-dir "$target_dir")
printf 'BUILD_TARGET=%s RELEASE_DIR=%q\n' "$native_target" "$release_dir"
run_cargo_stage tests cargo test --workspace --locked "${cargo_target[@]}"
run_cargo_stage release cargo build --workspace --locked --release "${cargo_target[@]}"
verify_source

install_home=$HOME
if [[ "$mode" == staging ]]; then
  install_home="$(mktemp -d "$HOME/huntsman-installer-stage.XXXXXX")"
  printf 'STAGED_HOME=%s\n' "$install_home"
fi
dest="$install_home/.local/bin"
mkdir -p "$dest"
lock="$dest/.huntsman-install.lock"
[[ ! -L "$lock" && ( ! -e "$lock" || -f "$lock" ) ]] ||
  fail 'Invalid installation lock path'
# Never truncate a pre-existing lock file before acquiring the lock.
exec 8>>"$lock" || fail 'Unable to open installation lock'
flock -w 30 8 || fail 'Another installation is in progress'
files=(huntsman-dingo manifest-compare hse-node doctor dingo_ui huntsman-service)
stage="$(mktemp -d "$dest/.huntsman-stage.XXXXXX")"
state_stage=''
state=''
replaced=()
receipts_replaced=()

finish_install() {
  local rc=$? name failed=0
  trap - EXIT INT TERM HUP
  if (( rc != 0 )); then
    # Restore receipts first, then binaries. Preserve backups if any restore fails.
    for name in "${receipts_replaced[@]}"; do
      if [[ -f "$state_stage/old/$name" ]]; then
        mv -fT -- "$state_stage/old/$name" "$state/$name" || failed=1
      else
        rm -f -- "$state/$name" || failed=1
      fi
    done
    for name in "${replaced[@]}"; do
      if [[ -f "$stage/old/$name" ]]; then
        mv -fT -- "$stage/old/$name" "$dest/$name" || failed=1
      else
        rm -f -- "$dest/$name" || failed=1
      fi
    done
  fi
  if (( failed )); then
    printf 'ROLLBACK_INCOMPLETE binaries=%s receipts=%s\n' "$stage/old" "$state_stage/old" >&2
    rc=1
  else
    rm -rf -- "$stage" || :
    if [[ -n "$state_stage" ]]; then rm -rf -- "$state_stage" || :; fi
  fi
  exit "$rc"
}
trap finish_install EXIT

# Prepare every executable and retain the previous installation before replacing anything.
mkdir "$stage/old"
for name in "${files[@]}"; do
  src="$release_dir/$name"
  if [[ "$name" == huntsman-service ]]; then
    src=scripts/huntsman-service.sh
  else
    [[ -x "$src" ]] || fail "Missing native executable: $name"
  fi
  [[ -f "$src" && ! -L "$src" ]] || fail "Invalid release artifact: $name"
  install -m 700 "$src" "$stage/$name"
  cmp -s "$src" "$stage/$name" || fail "Staged bytes differ: $name"
  if [[ -e "$dest/$name" || -L "$dest/$name" ]]; then
    [[ -f "$dest/$name" && ! -L "$dest/$name" ]] || fail "Unexpected installation path: $name"
    cp -p -- "$dest/$name" "$stage/old/$name"
  fi
done
"$stage/huntsman-dingo" status >/dev/null
(cd "$stage"; sha256sum "${files[@]}") > "$stage/artifacts.sha256"

if [[ "$mode" == production ]]; then
  state="$HOME/.local/state/huntsman-dingo"
  mkdir -p "$state"
  state_stage="$(mktemp -d "$state/.huntsman-receipt-stage.XXXXXX")"
  mkdir "$state_stage/old"
  for name in installed-receipt installed-github-sha; do
    if [[ -e "$state/$name" || -L "$state/$name" ]]; then
      [[ -f "$state/$name" && ! -L "$state/$name" ]] || fail "Invalid receipt path: $name"
      cp -p -- "$state/$name" "$state_stage/old/$name"
    fi
  done
  {
    printf '%s\n' "$head"
    cat "$stage/artifacts.sha256"
  } > "$state_stage/installed-receipt"
  printf '%s\n' "$head" > "$state_stage/installed-github-sha"
fi
verify_source

for name in "${files[@]}"; do
  replaced+=("$name")
  mv -fT -- "$stage/$name" "$dest/$name"
done
(cd "$dest"; sha256sum -c "$stage/artifacts.sha256") >&2
"$dest/huntsman-dingo" status >/dev/null
verify_source

if [[ "$mode" == staging ]]; then
  cp -- "$stage/artifacts.sha256" "$install_home/staged-sha256.txt"
  printf 'STAGED_BASE=%s\nSTAGED_TREE=%s\n' "$head" "$expected_tree" > "$install_home/staged-receipt"
  printf 'STAGED_TREE=%s\nPRODUCTION_INSTALL=NOT_RUN\n' "$expected_tree"
  exit 0
fi

for name in installed-receipt installed-github-sha; do
  receipts_replaced+=("$name")
  mv -fT -- "$state_stage/$name" "$state/$name"
done
printf 'INSTALLED_GITHUB_MAIN=%s\n' "$head"
