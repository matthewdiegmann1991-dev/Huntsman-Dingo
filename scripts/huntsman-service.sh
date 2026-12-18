#!/data/data/com.termux/files/usr/bin/bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
STATE="${HUNTSMAN_STATE_DIR:-$HOME/.local/state/huntsman-dingo}"
mkdir -p "$STATE"
chmod 700 "$STATE"

usage() {
  echo 'Usage: huntsman-service start [port] | stop [port] | status [port] | list | logs [port] | stack start|stop|status'
}

valid_port() {
  [[ "$1" =~ ^[0-9]{1,5}$ ]] && ((10#$1 >= 1024 && 10#$1 <= 65535))
}

pidfile_for() {
  local name="$1" port="${2:-}"
  if [[ "$name" == huntsman-dingo && -n "$port" ]]; then
    printf '%s/instance-%s.pid' "$STATE" "$port"
  else
    printf '%s/service-%s.pid' "$STATE" "$name"
  fi
}

logfile_for() {
  local name="$1" port="${2:-}"
  if [[ "$name" == huntsman-dingo && -n "$port" ]]; then
    printf '%s/instance-%s.log' "$STATE" "$port"
  else
    printf '%s/service-%s.log' "$STATE" "$name"
  fi
}

binary_for() {
  local name="$1"
  local candidate
  for candidate in "$HOME/.local/bin/$name" "$ROOT/target/release/$name" "$ROOT/target/debug/$name"; do
    if [[ -x "$candidate" ]]; then
      printf '%s' "$candidate"
      return 0
    fi
  done
  echo "Binary missing: $name" >&2
  return 3
}

alive() {
  local name="$1" pidfile="$2" pid command
  [[ -s "$pidfile" ]] || return 1
  read -r pid < "$pidfile"
  [[ "$pid" =~ ^[0-9]+$ ]] || return 1
  kill -0 "$pid" 2>/dev/null || return 1
  command="$(ps -p "$pid" -o args= 2>/dev/null || :)"
  [[ "$command" == *"$name"* ]]
}

start_named() {
  local name="$1" port="$2" path="$3"
  shift 3
  local pidfile logfile binary pid
  pidfile="$(pidfile_for "$name" "$port")"
  logfile="$(logfile_for "$name" "$port")"
  if alive "$name" "$pidfile"; then
    if curl --silent --fail --max-time 2 "http://127.0.0.1:$port$path" >/dev/null; then
      echo "ALREADY_RUNNING service=$name port=$port pid=$(cat "$pidfile")"
      STARTED_NOW=0
      return 0
    fi
    echo "Service process exists but health check failed: $name" >&2
    return 1
  fi

  binary="$(binary_for "$name")" || return
  nohup setsid "$binary" "$@" </dev/null >>"$logfile" 2>&1 &
  pid=$!
  printf '%s\n' "$pid" > "$pidfile"
  for _ in {1..20}; do
    if alive "$name" "$pidfile" &&
      curl --silent --fail --max-time 1 "http://127.0.0.1:$port$path" >/dev/null; then
      echo "RUNNING service=$name port=$port pid=$pid"
      STARTED_NOW=1
      return 0
    fi
    if ! kill -0 "$pid" 2>/dev/null; then
      break
    fi
    sleep 0.25
  done

  echo "START_FAILED service=$name log=$logfile" >&2
  kill "$pid" 2>/dev/null || :
  rm -f "$pidfile"
  return 1
}

stop_named() {
  local name="$1" port="${2:-}" pidfile pid
  pidfile="$(pidfile_for "$name" "$port")"
  if ! alive "$name" "$pidfile"; then
    rm -f "$pidfile"
    echo "NOT_RUNNING service=$name"
    return 0
  fi

  read -r pid < "$pidfile"
  kill "$pid"
  for _ in {1..20}; do
    if ! kill -0 "$pid" 2>/dev/null; then
      rm -f "$pidfile"
      echo "STOPPED service=$name pid=$pid"
      return 0
    fi
    sleep 0.1
  done
  echo "STOP_TIMEOUT service=$name pid=$pid" >&2
  return 1
}

status_named() {
  local name="$1" port="$2" path="$3" pidfile
  pidfile="$(pidfile_for "$name" "$port")"
  if alive "$name" "$pidfile" &&
    curl --silent --fail --max-time 2 "http://127.0.0.1:$port$path" >/dev/null; then
    echo "RUNNING service=$name port=$port pid=$(cat "$pidfile")"
    return 0
  fi
  echo "STOPPED service=$name port=$port"
  return 1
}

start_core() {
  local port="$1"
  start_named huntsman-dingo "$port" /api/status serve "$port"
}

stack_start() {
  local started=() name
  STARTED_NOW=0
  if ! start_core 18865; then
    return 1
  fi
  [[ "$STARTED_NOW" == 1 ]] && started+=(huntsman-dingo)

  if ! start_named manifest-compare 18866 / --serve; then
    for name in "${started[@]}"; do stop_named "$name" 18865 || :; done
    return 1
  fi
  [[ "$STARTED_NOW" == 1 ]] && started+=(manifest-compare)

  local staywatch
  staywatch="$(binary_for staywatch-engine)" || {
    for name in "${started[@]}"; do stop_named "$name" 18865 || :; done
    return 1
  }
  if ! "$staywatch" init; then
    for name in "${started[@]}"; do stop_named "$name" 18865 || :; done
    return 1
  fi
  if ! start_named staywatch-engine 8765 /api/status serve; then
    for name in "${started[@]}"; do stop_named "$name" 18865 || :; done
    return 1
  fi
  [[ "$STARTED_NOW" == 1 ]] && started+=(staywatch-engine)

  if ! start_named hse-node 18867 /api/status; then
    for name in "${started[@]}"; do stop_named "$name" 18865 || :; done
    return 1
  fi
}

stack_stop() {
  local failed=0
  stop_named hse-node || failed=1
  stop_named staywatch-engine || failed=1
  stop_named manifest-compare || failed=1
  stop_named huntsman-dingo 18865 || failed=1
  return "$failed"
}

stack_status() {
  local failed=0
  status_named huntsman-dingo 18865 /api/status || failed=1
  status_named manifest-compare 18866 / || failed=1
  status_named staywatch-engine 8765 /api/status || failed=1
  status_named hse-node 18867 /api/status || failed=1
  return "$failed"
}

cmd="${1:-}"
case "$cmd" in
  start|stop|status|logs)
    port="${2:-18865}"
    valid_port "$port" || { echo 'Invalid port (1024-65535)' >&2; exit 2; }
    ;;
  list)
    for pidfile in "$STATE"/instance-*.pid; do
      [[ -e "$pidfile" ]] || continue
      port="${pidfile##*/instance-}"
      port="${port%.pid}"
      if alive huntsman-dingo "$pidfile"; then
        echo "huntsman-dingo RUNNING port=$port pid=$(cat "$pidfile")"
      else
        echo "huntsman-dingo STOPPED port=$port"
      fi
    done
    for name in manifest-compare staywatch-engine hse-node; do
      pidfile="$(pidfile_for "$name")"
      if alive "$name" "$pidfile"; then
        echo "$name RUNNING pid=$(cat "$pidfile")"
      elif [[ -e "$pidfile" ]]; then
        echo "$name STOPPED"
      fi
    done
    exit 0
    ;;
  stack)
    action="${2:-}"
    case "$action" in
      start) stack_start ;;
      stop) stack_stop ;;
      status) stack_status ;;
      *) usage; exit 2 ;;
    esac
    exit $?
    ;;
  *)
    usage
    exit 2
    ;;
esac

case "$cmd" in
  start)
    STARTED_NOW=0
    start_core "$port"
    ;;
  stop)
    stop_named huntsman-dingo "$port"
    ;;
  status)
    status_named huntsman-dingo "$port" /api/status
    ;;
  logs)
    logfile="$(logfile_for huntsman-dingo "$port")"
    tail -n 40 "$logfile" 2>/dev/null || echo 'No logs'
    ;;
esac
