#!/data/data/com.termux/files/usr/bin/bash
set -euo pipefail
umask 077

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
STATE="${HUNTSMAN_STATE_DIR:-$HOME/.local/state/huntsman-dingo}"
DEFAULT_PORT=8080

usage() {
  echo 'Usage: huntsman-service start [port] | stop [port] | status [port] | list | logs [port] | lock-status | stack start|stop|status'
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

# The log is local service state, not an arbitrary file or stream.
log_path_safe() {
  [[ ! -L "$1" ]] && [[ ! -e "$1" || -f "$1" ]]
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

valid_pid() {
  [[ "$1" =~ ^[1-9][0-9]{0,9}$ ]] &&
    ((10#$1 > 1 && 10#$1 <= 2147483647))
}

# Numeric PID files remain compatible with existing status consumers.
# A separate Rust-derived identity is required before any signal is sent.
owned_pid() {
  local name="$1" pidfile="$2" pid token actual binary helper
  [[ -s "$pidfile" && -s "$pidfile.identity" &&
     ! -L "$pidfile" && ! -L "$pidfile.identity" ]] || return 1
  read -r pid < "$pidfile" || return 1
  valid_pid "$pid" || return 1
  read -r token < "$pidfile.identity" || return 1
  binary="$(binary_for "$name")" || return 1
  helper="$(binary_for huntsman-dingo)" || return 1
  actual="$("$helper" service-identity "$pid" "$binary" 2>/dev/null)" || return 1
  [[ "$token" == "$actual" ]] || return 1
  printf '%s\n' "$pid"
}

alive() {
  owned_pid "$@" >/dev/null
}

# Refuse to adopt, overwrite or signal a live legacy/unverified PID.
record_needs_attention() {
  local pidfile="$1" pid
  [[ -e "$pidfile" || -L "$pidfile" ]] || return 1
  [[ ! -L "$pidfile" && -f "$pidfile" ]] || return 0
  read -r pid < "$pidfile" || return 0
  valid_pid "$pid" || return 0
  [[ -d "/proc/$pid" ]] || kill -0 "$pid" 2>/dev/null
}

LOCK_OWNER_TOKEN=
release_mutation() {
  local lock="$STATE/.service-mutation.lock" record
  if [[ -n "$LOCK_OWNER_TOKEN" ]]; then
    [[ -f "$lock/owner" && ! -L "$lock/owner" ]] || return 0
    record="$(cat -- "$lock/owner" 2>/dev/null)" || return 0
    [[ "$record" == "$$"$'\n'"$LOCK_OWNER_TOKEN" ]] || return 0
    rm -f -- "$lock/owner" || return 0
  elif [[ -e "$lock/owner" || -L "$lock/owner" ]]; then
    return 0
  fi
  rmdir -- "$lock" 2>/dev/null || :
}

lock_mutation() {
  local lock="$STATE/.service-mutation.lock" helper token
  # Initialise state only for commands that acquire the mutation lock.
  # Explicit checks are required because callers use conditional execution.
  [[ "$STATE" == /* && ! -L "$STATE" ]] || {
    echo "INVALID_SERVICE_STATE: $STATE" >&2
    return 1
  }
  mkdir -p "$STATE" || return 1
  [[ -d "$STATE" && ! -L "$STATE" ]] || {
    echo "INVALID_SERVICE_STATE: $STATE" >&2
    return 1
  }
  chmod 700 "$STATE" || return 1
  export HUNTSMAN_STATE_DIR="$STATE"
  # A stop must remain possible even if a caller supplied an invalid database
  # override after startup. Only start operations validate and export the DB.
  if [[ "$cmd" == start || ( "$cmd" == stack && "${2:-}" == start ) ]]; then
    export HUNTSMAN_INVESTIGATIONS_DB="${HUNTSMAN_INVESTIGATIONS_DB:-$STATE/investigations.sqlite3}"
    [[ "$HUNTSMAN_INVESTIGATIONS_DB" == /* ]] || {
      echo "INVALID_INVESTIGATIONS_DB: absolute path required" >&2
      return 1
    }
  fi
  if ! mkdir -- "$lock" 2>/dev/null; then
    echo "SERVICE_LOCKED: $lock (use lock-status to inspect; do not clear an unverified lock)" >&2
    return 1
  fi
  trap release_mutation EXIT
  # Owner evidence is diagnostic only. The exclusive mkdir remains the lock.
  if helper="$(binary_for huntsman-dingo 2>/dev/null)" &&
     token="$("$helper" service-identity "$$" "/proc/$$/exe" 2>/dev/null)" &&
     [[ -n "$token" ]]; then
    LOCK_OWNER_TOKEN="$token"
    if ! printf '%s\n%s\n' "$$" "$token" > "$lock/owner"; then
      echo "SERVICE_LOCK_OWNER_UNRECORDED" >&2
      return 1
    fi
  fi
  return 0
}

lock_status() {
  local helper
  if ! helper="$(binary_for huntsman-dingo 2>/dev/null)"; then
    echo "LOCK_STATUS_UNAVAILABLE"
    return 1
  fi
  "$helper" service-lock-status "$STATE/.service-mutation.lock"
}

listener_ready() {
  local name="$1" port="$2" path="$3" pidfile="$4" seconds="$5" pid reply
  pid="$(owned_pid "$name" "$pidfile")" || return 1
  if [[ "$name" == huntsman-dingo ]]; then
    reply="$(curl --noproxy '*' --silent --fail --max-time "$seconds" \
      "http://127.0.0.1:$port/api/service")" || return 1
    [[ "$reply" == "$pid" ]] || return 1
  fi
  curl --noproxy '*' --silent --fail --max-time "$seconds" \
    "http://127.0.0.1:$port$path" >/dev/null
  if [[ "$name" == huntsman-dingo ]]; then
    curl --noproxy '*' --silent --fail --max-time "$seconds" \
      "http://127.0.0.1:$port/api/investigations" >/dev/null || return 1
  fi
}

start_named() {
  local name="$1" port="$2" path="$3"
  shift 3
  local pidfile logfile binary pid token helper
  pidfile="$(pidfile_for "$name" "$port")"
  logfile="$(logfile_for "$name" "$port")"
  if [[ -L "$pidfile" || -L "$pidfile.identity" ]]; then
    echo "Refusing service state symlink: $name" >&2
    return 1
  fi
  if ! log_path_safe "$logfile"; then
    echo "UNSAFE_LOG_PATH: $logfile" >&2
    return 1
  fi
  if alive "$name" "$pidfile"; then
    if listener_ready "$name" "$port" "$path" "$pidfile" 2; then
      echo "ALREADY_RUNNING service=$name port=$port pid=$(cat "$pidfile")"
      STARTED_NOW=0
      return 0
    fi
    echo "Service process exists but health check failed: $name" >&2
    return 1
  fi

  if record_needs_attention "$pidfile"; then
    echo "UNVERIFIED_PROCESS service=$name; existing PID record left untouched" >&2
    return 1
  fi
  binary="$(binary_for "$name")" || return
  helper="$(binary_for huntsman-dingo)" || return
  # Check that the installed helper can inspect this same-user shell before
  # launching anything. Older binaries and restricted procfs fail closed.
  if ! "$helper" service-identity "$$" "/proc/$$/exe" >/dev/null 2>&1; then
    echo "SERVICE_IDENTITY_UNAVAILABLE: compatible binary and process access required" >&2
    return 1
  fi
  rm -f -- "$pidfile.identity"
  nohup setsid "$binary" "$@" </dev/null >>"$logfile" 2>&1 &
  pid=$!
  printf '%s\n' "$pid" > "$pidfile"
  for _ in {1..20}; do
    if [[ ! -s "$pidfile.identity" ]] &&
       token="$("$helper" service-identity "$pid" "$binary" 2>/dev/null)"; then
      printf '%s\n' "$token" > "$pidfile.identity"
    fi
    if listener_ready "$name" "$port" "$path" "$pidfile" 1; then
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
  if [[ "$(owned_pid "$name" "$pidfile" || :)" == "$pid" ]]; then
    kill "$pid" 2>/dev/null || :
  fi
  if ! record_needs_attention "$pidfile"; then
    rm -f -- "$pidfile" "$pidfile.identity"
  fi
  return 1
}

stop_named() {
  local name="$1" port="${2:-}" pidfile pid
  pidfile="$(pidfile_for "$name" "$port")"
  if ! pid="$(owned_pid "$name" "$pidfile")"; then
    if record_needs_attention "$pidfile"; then
      echo "UNVERIFIED_PROCESS service=$name; no signal sent" >&2
      return 1
    fi
    rm -f -- "$pidfile" "$pidfile.identity"
    echo "NOT_RUNNING service=$name"
    return 0
  fi

  kill "$pid"
  for _ in {1..20}; do
    if ! kill -0 "$pid" 2>/dev/null; then
      rm -f -- "$pidfile" "$pidfile.identity"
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
  if listener_ready "$name" "$port" "$path" "$pidfile" 2; then
    echo "RUNNING service=$name port=$port pid=$(cat "$pidfile")"
    return 0
  fi
  if record_needs_attention "$pidfile"; then
    echo "UNVERIFIED_OR_UNHEALTHY service=$name port=$port"
  else
    echo "STOPPED service=$name port=$port"
  fi
  return 1
}

start_core() {
  local port="$1"
  start_named huntsman-dingo "$port" /api/status serve "$port"
}

rollback_started() {
  local name
  local started=("$@")
  local i
  # Reverse startup order; preserve services that were already running.
  for (( i=${#started[@]}-1; i>=0; i-- )); do
    name="${started[i]}"
    if [[ "$name" == huntsman-dingo ]]; then
      stop_named "$name" "$DEFAULT_PORT" || :
    else
      stop_named "$name" || :
    fi
  done
}

stack_start() {
  local started=()
  STARTED_NOW=0
  if ! start_core "$DEFAULT_PORT"; then
    return 1
  fi
  [[ "$STARTED_NOW" == 1 ]] && started+=(huntsman-dingo)

  if ! start_named manifest-compare 18866 / --serve; then
    rollback_started "${started[@]}"
    return 1
  fi
  [[ "$STARTED_NOW" == 1 ]] && started+=(manifest-compare)

  if ! start_named hse-node 18867 /api/status; then
    rollback_started "${started[@]}"
    return 1
  fi
}

stack_stop() {
  local failed=0
  stop_named hse-node || failed=1
  stop_named manifest-compare || failed=1
  stop_named huntsman-dingo "$DEFAULT_PORT" || failed=1
  return "$failed"
}

stack_status() {
  local failed=0
  status_named huntsman-dingo "$DEFAULT_PORT" /api/status || failed=1
  status_named manifest-compare 18866 / || failed=1
  status_named hse-node 18867 /api/status || failed=1
  return "$failed"
}

cmd="${1:-}"
case "$cmd" in
  start|stop|status|logs)
    port="${2:-$DEFAULT_PORT}"
    valid_port "$port" || { echo 'Invalid port (1024-65535)' >&2; exit 2; }
    port="$((10#$port))"
    if [[ "$cmd" == start || "$cmd" == stop ]]; then
      lock_mutation || exit 1
    fi
    ;;
  lock-status)
    lock_status
    exit $?
    ;;
  list)
    for pidfile in "$STATE"/instance-*.pid; do
      [[ -e "$pidfile" ]] || continue
      port="${pidfile##*/instance-}"
      port="${port%.pid}"
      if alive huntsman-dingo "$pidfile"; then
        echo "huntsman-dingo RUNNING port=$port pid=$(cat "$pidfile")"
      elif record_needs_attention "$pidfile"; then
        echo "huntsman-dingo UNVERIFIED port=$port"
      else
        echo "huntsman-dingo STOPPED port=$port"
      fi
    done
    for name in manifest-compare hse-node; do
      pidfile="$(pidfile_for "$name")"
      if alive "$name" "$pidfile"; then
        echo "$name RUNNING pid=$(cat "$pidfile")"
      elif record_needs_attention "$pidfile"; then
        echo "$name UNVERIFIED"
      elif [[ -e "$pidfile" ]]; then
        echo "$name STOPPED"
      fi
    done
    exit 0
    ;;
  stack)
    action="${2:-}"
    case "$action" in
      start) lock_mutation && stack_start ;;
      stop) lock_mutation && stack_stop ;;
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
    if ! log_path_safe "$logfile"; then
      echo "UNSAFE_LOG_PATH: $logfile" >&2
      exit 1
    fi
    if [[ -e "$logfile" ]]; then
      tail -n 40 -- "$logfile"
    else
      echo 'No logs'
    fi
    ;;
esac
