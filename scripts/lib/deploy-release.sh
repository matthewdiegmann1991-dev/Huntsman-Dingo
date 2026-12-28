# Shared transactional deployment. Source in a dedicated process, with the
# caller's source guard, mode, release_dir, head and expected_tree set.
[[ ${mode:-} == staging || ${mode:-} == production ]] || exit 2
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
