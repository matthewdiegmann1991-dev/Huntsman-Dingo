#!/data/data/com.termux/files/usr/bin/sh
set -eu
umask 077
cd "$(dirname "$0")/.."
[ "$(uname -m)" = aarch64 ] && [ "$(id -u)" != 0 ] &&
[ "$PREFIX" = /data/data/com.termux/files/usr ] &&
[ -n "$(getprop ro.build.version.release)" ] ||
  { echo "Requires unrooted Android AArch64 Termux" >&2; exit 2; }
for cmd in cargo rustc curl llvm-readelf awk git sha256sum termux-wake-lock termux-wake-unlock; do
  command -v "$cmd" >/dev/null || { echo "Missing $cmd" >&2; exit 3; }
done
rustc -vV | grep -qx 'host: aarch64-linux-android'
sha=$(git rev-parse HEAD)
[ -z "$(git status --porcelain --untracked-files=no)" ] || exit 4
printf 'HEAD=%s\n' "$sha"
export RUSTFLAGS="-C target-cpu=native -C link-arg=-Wl,-z,max-page-size=16384"
export CARGO_BUILD_JOBS=2
export CARGO_TARGET_DIR="$PWD/target"
unset HUNTSMAN_INVESTIGATIONS_DB
termux-wake-lock
pid=
cleanup() {
  if [ -n "$pid" ]; then
    kill "$pid" 2>/dev/null || :
    wait "$pid" 2>/dev/null || :
  fi
  termux-wake-unlock || :
}
trap cleanup EXIT
trap 'exit 130' INT TERM HUP
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo build --locked --release -p huntsman-dingo --bin huntsman-dingo
exe="$PWD/target/release/huntsman-dingo"
llvm-readelf -h "$exe" | grep -Eq 'Machine: +AArch64'
llvm-readelf -lW "$exe" | awk '
function number(s, i,n,d) {
  if(s !~ /^0x[[:xdigit:]]+$/) exit 1
  for(i=3;i<=length(s);i++) {
    d=index("0123456789abcdef",tolower(substr(s,i,1)))-1
    n=n*16+d
  }
  return n
}
$1=="LOAD" {
  a=number($NF)
  if(a<16384 || number($2)%a != number($3)%a) exit 1
  while(a>1 && a%2==0) a/=2
  if(a!=1) exit 1
  count++
}
END {if(!count) exit 1; print "Aligned PT_LOAD segments",count}'
deps=$(llvm-readelf -d "$exe")
if printf '%s\n' "$deps" | grep -Eq 'lib(ssl|crypto|sqlite3)\.so|libc\.so\.6'; then
  echo "Unexpected dynamic library" >&2
  exit 5
fi
cargo test --locked --release -p huntsman-dingo --test active_rss -- --nocapture
"$exe" install
installed="$PREFIX/bin/huntsman-dingo"
cmp "$exe" "$installed"
"$installed" doctor
"$installed" serve 18865 &
pid=$!
url=http://127.0.0.1:18865
probe() { curl --noproxy '*' -fsS --max-time 3 "$url$1"; }
i=0
until [ "$(probe /api/service 2>/dev/null || :)" = "$pid" ]; do
  kill -0 "$pid"
  i=$((i+1))
  [ "$i" -lt 30 ] || exit 6
  sleep 0.2
done
[ "$(probe /api/status)" = "$("$installed" status)" ]
probe / | grep -q 'id="case-map"'
[ "$(probe /api/service)" = "$pid" ]
[ "$(git rev-parse HEAD)" = "$sha" ]
sha256sum "$installed"
printf 'NATIVE_IMPORT_AND_HTTP_PASS %s\n' "$sha"
