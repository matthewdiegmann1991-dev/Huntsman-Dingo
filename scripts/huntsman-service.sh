#!/data/data/com.termux/files/usr/bin/bash
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
STATE="${HUNTSMAN_STATE_DIR:-$HOME/.local/state/huntsman-dingo}"
mkdir -p "$STATE"; chmod 700 "$STATE"
usage(){ echo 'Usage: huntsman-service.sh start [port] | stop [port] | status [port] | list | logs [port]'; }
valid_port(){ [[ "$1" =~ ^[0-9]{1,5}$ ]] && ((10#$1 >= 1024 && 10#$1 <= 65535)); }
alive(){ local pid; [[ -s "$1" ]] || return 1; read -r pid < "$1"; [[ "$pid" =~ ^[0-9]+$ ]] || return 1; kill -0 "$pid" 2>/dev/null || return 1; local cmd; cmd="$(ps -p "$pid" -o args= 2>/dev/null || :)"; [[ "$cmd" == *huntsman-dingo* ]]; }
cmd="${1:-}"; port="${2:-18865}";
case "$cmd" in
 start|stop|status|logs) valid_port "$port" || { echo 'Invalid port (1024-65535)' >&2; exit 2; };;
 list) for f in "$STATE"/instance-*.pid; do [[ -e "$f" ]] || continue; p="${f##*/instance-}"; p="${p%.pid}"; if alive "$f"; then echo "$p RUNNING $(cat "$f")"; else echo "$p STOPPED"; fi; done; exit 0;;
 *) usage; exit 2;;
esac
pidfile="$STATE/instance-$port.pid"; logfile="$STATE/instance-$port.log"
case "$cmd" in
 start)
  if alive "$pidfile"; then echo "ALREADY_RUNNING port=$port pid=$(cat "$pidfile")"; exit 0; fi
  binary="$HOME/.local/bin/huntsman-dingo"
  if [[ ! -x "$binary" ]]; then binary="$ROOT/target/debug/huntsman-dingo"; fi
  [[ -x "$binary" ]] || { echo 'Binary missing: run the verified GitHub installer' >&2; exit 3; }
  # No terminal attachment; stdout and stderr redirected to per-instance log.
  nohup setsid "$binary" serve "$port" </dev/null >>"$logfile" 2>&1 & pid=$!; echo "$pid" > "$pidfile"
  for _ in 1 2 3 4 5 6 7 8 9 10; do
   if curl --silent --fail --max-time 1 "http://127.0.0.1:$port/api/status" >/dev/null; then echo "RUNNING port=$port pid=$pid url=http://127.0.0.1:$port/"; exit 0; fi
   if ! kill -0 "$pid" 2>/dev/null; then break; fi
   sleep 0.3
  done
  echo "START_FAILED port=$port log=$logfile" >&2; exit 1;;
 stop)
  if ! alive "$pidfile"; then echo "NOT_RUNNING port=$port"; exit 0; fi
  pid="$(cat "$pidfile")"; kill "$pid"; echo "STOP_REQUESTED port=$port pid=$pid";;
 status)
  if alive "$pidfile" && curl --silent --fail --max-time 2 "http://127.0.0.1:$port/api/status" >/dev/null; then echo "RUNNING port=$port pid=$(cat "$pidfile")"; else echo "STOPPED port=$port"; exit 1; fi;;
 logs) tail -n 40 "$logfile" 2>/dev/null || echo 'No logs';;
esac
