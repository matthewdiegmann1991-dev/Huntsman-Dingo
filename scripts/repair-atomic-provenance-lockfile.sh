#!/usr/bin/env bash
# Repair and validate the atomic-publication dependency lockfile in an isolated worktree.
set -Eeuo pipefail
repo="${HOME}/Huntsman-Dingo"
branch="fix/android-atomic-provenance-publication-20261227"
expected="${1:-8f9c33caa3f47d72b60c4ba8a9d4a6ba4889519b}"
root="${HOME}/.cache/huntsman-lock-repair"
work="$root/worktrees/$expected"
mkdir -p "$root/worktrees"
cd "$repo"
git fetch origin "refs/heads/$branch"
actual="$(git rev-parse FETCH_HEAD^{commit})"
if [[ "$actual" != "$expected" ]]; then
  printf 'BLOCKED: remote branch moved: expected=%s actual=%s\n' "$expected" "$actual" >&2
  exit 2
fi
if [[ -e "$work" ]]; then
  [[ -d "$work" ]] && git -C "$work" rev-parse --is-inside-work-tree >/dev/null || exit 2
  git worktree list --porcelain | grep -Fxq "worktree $work" || exit 2
else
  git worktree add --detach "$work" "$expected"
fi
cd "$work"
[[ "$(git rev-parse HEAD)" == "$expected" ]] || exit 2
[[ -z "$(git status --porcelain)" ]] || { echo 'BLOCKED: dirty worktree' >&2; exit 2; }
export CARGO_TARGET_DIR="$root/target"
cargo generate-lockfile
git diff --check
if ! grep -A 15 '^name = "rustix"$' Cargo.lock | grep -q '^version = '; then
  echo 'FAIL: rustix missing from generated Cargo.lock' >&2
  exit 1
fi
cargo fmt --all -- --check
cargo check --locked -p manifest-compare -j 1
cargo clippy --locked -p manifest-compare --all-targets -j 1 -- -D warnings
cargo test --locked -j 1 -p manifest-compare --bin provenance-audit -- --nocapture
cargo run --locked -p xtask -- gate full
printf '\nPASS: all gates on isolated worktree HEAD=%s\n' "$expected"
printf 'LOCKFILE_DIFF_BEGIN\n'
git diff -- Cargo.lock
printf 'LOCKFILE_DIFF_END\n'
printf 'LOCKFILE_SHA256='
sha256sum Cargo.lock
printf 'WORKTREE=%s\n' "$work"
printf 'NOTICE: generated lockfile remains uncommitted; review diff before committing.\n'
