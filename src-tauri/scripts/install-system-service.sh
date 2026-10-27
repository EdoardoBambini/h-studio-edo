#!/usr/bin/env bash
set -euo pipefail

# Called through pkexec by the desktop application. The runner always uses the
# requesting normal account; no model or application binary runs as root.
if [[ $# -ne 5 ]]; then
  echo 'Expected enable|disable|start|stop, numeric UID, executable, resources and data directory.' >&2
  exit 2
fi
mode=$1
target_uid=$2
executable=$3
resources=$4
data_directory=$5
if [[ $(id -u) -ne 0 || ! $target_uid =~ ^[0-9]+$ || $target_uid == 0 ]]; then
  echo 'A non-root user and an authenticated administrator are required.' >&2
  exit 2
fi
requesting_uid=${PKEXEC_UID:-${SUDO_UID:-}}
if [[ -z $requesting_uid || $requesting_uid != "$target_uid" ]]; then
  echo 'The service account must match the authenticated requesting user.' >&2
  exit 2
fi
if [[ $mode != enable && $mode != disable && $mode != start && $mode != stop ]]; then
  echo 'Invalid service operation.' >&2
  exit 2
fi
for value in "$executable" "$resources" "$data_directory"; do
  if [[ $value != /* || $value == *$'\n'* || $value == *$'\r'* ]]; then
    echo 'Service paths must be absolute paths without line breaks.' >&2
    exit 2
  fi
done
passwd_entry=$(getent passwd "$target_uid")
IFS=: read -r username ignored passwd_uid primary_gid ignored home_directory ignored <<< "$passwd_entry"
if [[ $passwd_uid != "$target_uid" || -z $username || $home_directory != /* ]]; then
  echo 'The requesting user does not have a valid local account.' >&2
  exit 2
fi
unit_name="llama-deck-${target_uid}.service"
unit_path="/etc/systemd/system/${unit_name}"
managed_marker="# Llama Deck managed service; UID=$target_uid"
lock_directory=/run/llama-deck
if [[ -L $lock_directory || ( -e $lock_directory && ! -d $lock_directory ) ]]; then
  echo 'The administrator service lock directory is invalid.' >&2
  exit 2
fi
install -d -o root -g root -m 0700 -- "$lock_directory"
if [[ $(stat -c %u -- "$lock_directory") != 0 ]]; then
  echo 'The service lock directory must be owned by root.' >&2
  exit 2
fi
exec 9>"$lock_directory/install-${target_uid}.lock"
flock -n 9 || { echo 'Another Llama Deck service installation is in progress.' >&2; exit 2; }

managed_unit() {
  local marker=
  [[ -f $unit_path && ! -L $unit_path ]] || return 1
  [[ $(stat -c %u -- "$unit_path") == 0 ]] || return 1
  IFS= read -r marker < "$unit_path" || true
  [[ $marker == "$managed_marker" ]]
}
if [[ -e $unit_path || -L $unit_path ]]; then
  if ! managed_unit; then
    echo 'The existing unit is not a regular root-owned Llama Deck unit; it will not be replaced.' >&2
    exit 2
  fi
fi
# Bound all systemd calls, including rollback. The service itself has a shorter
# shutdown limit, so a stalled system manager cannot hang the privilege helper.
systemctl_safe() {
  timeout --signal=TERM --kill-after=5s 45s systemctl "$@"
}
enabled_state() {
  local state= status=0
  state=$(systemctl_safe is-enabled "$unit_name" 2>/dev/null) || status=$?
  case "$status" in
    0|1|3|4) printf '%s' "$state" ;;
    *) echo 'Unable to read the managed service startup state.' >&2; return 1 ;;
  esac
}
active_state() {
  local status=0
  systemctl_safe is-active --quiet "$unit_name" || status=$?
  case "$status" in
    0) printf true ;;
    3|4) printf false ;;
    *) echo 'Unable to read the managed service runtime state.' >&2; return 1 ;;
  esac
}
systemctl_safe show --property=Version --value >/dev/null
fragment=$(systemctl_safe show --property=FragmentPath --value "$unit_name")
if [[ -n $fragment && $fragment != "$unit_path" ]]; then
  echo 'A unit with this name is provided by another location; it will not be changed.' >&2
  exit 2
fi
before_enabled=$(enabled_state)
case "$before_enabled" in
  enabled|enabled-runtime|disabled|static|indirect|not-found|'') ;;
  *) echo "Unsupported existing unit state: $before_enabled; no changes were made." >&2; exit 2 ;;
esac
before_active=$(active_state)
before_unit=false
if [[ -f $unit_path ]]; then before_unit=true; fi
if [[ $before_unit == false && ( $before_active == true || $before_enabled == enabled* ) ]]; then
  echo 'An active or enabled unit has no managed unit file; repair that unit before changing it.' >&2
  exit 2
fi
if [[ ( $mode == disable || $mode == stop ) && $before_unit == false ]]; then exit 0; fi

transaction=$(mktemp -d /etc/systemd/system/.llama-deck-change.XXXXXX)
mutating=false
rollback() {
  local failed=false load_state=
  echo 'Service configuration failed; restoring its previous unit and startup state.' >&2
  if [[ -e $unit_path || -L $unit_path ]]; then
    if ! managed_unit; then
      echo 'The unit changed outside this transaction; refusing to overwrite it during rollback.' >&2
      return 1
    fi
  fi
  if load_state=$(systemctl_safe show --property=LoadState --value "$unit_name"); then
    if [[ $load_state != not-found && -n $load_state ]]; then
      systemctl_safe stop "$unit_name" || failed=true
    fi
  else failed=true
  fi
  if [[ -f $unit_path ]]; then systemctl_safe disable "$unit_name" || failed=true; fi
  if [[ $before_unit == true ]]; then
    if cp -p -- "$transaction/previous.service" "$transaction/restored.service"; then
      mv -f -- "$transaction/restored.service" "$unit_path" || failed=true
    else failed=true
    fi
  elif [[ -e $unit_path || -L $unit_path ]]; then
    if managed_unit; then rm -f -- "$unit_path" || failed=true; else failed=true; fi
  fi
  systemctl_safe daemon-reload || failed=true
  case "$before_enabled" in
    enabled) systemctl_safe enable "$unit_name" || failed=true ;;
    enabled-runtime) systemctl_safe enable --runtime "$unit_name" || failed=true ;;
  esac
  if [[ $before_active == true ]]; then
    systemctl_safe start "$unit_name" || failed=true
  fi
  local restored_active=
  if restored_active=$(active_state); then
    [[ $restored_active == "$before_active" ]] || failed=true
  else failed=true
  fi
  if [[ $before_unit == true ]]; then
    cmp -s -- "$transaction/previous.service" "$unit_path" || failed=true
  elif [[ -e $unit_path || -L $unit_path ]]; then failed=true
  fi
  local restored_enabled=
  restored_enabled=$(enabled_state) || failed=true
  if [[ $before_enabled == not-found || -z $before_enabled ]]; then
    [[ $restored_enabled == not-found || -z $restored_enabled ]] || failed=true
  else
    [[ $restored_enabled == "$before_enabled" ]] || failed=true
  fi
  [[ $failed == false ]]
}
finish() {
  local status=$?
  trap - EXIT HUP INT TERM
  set +e
  if [[ $status -ne 0 && $mutating == true ]]; then
    if rollback; then
      status=1
    else
      echo 'Rollback incomplete. The app must refresh the managed service state before another operation.' >&2
      status=75
    fi
  fi
  rm -rf -- "$transaction"
  exit "$status"
}
trap finish EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
if [[ $before_unit == true ]]; then cp -p -- "$unit_path" "$transaction/previous.service"; fi
if [[ $mode == disable ]]; then
  mutating=true
  systemctl_safe disable "$unit_name"
  after_enabled=$(enabled_state)
  case "$after_enabled" in
    disabled|static|indirect) ;;
    *) echo 'The service remains enabled after disabling it.' >&2; exit 1 ;;
  esac
  after_active=$(active_state)
  if [[ $after_active != "$before_active" ]]; then
    echo 'Changing boot startup unexpectedly changed the running service.' >&2
    exit 1
  fi
  exit 0
fi
if [[ $mode == stop ]]; then
  mutating=true
  systemctl_safe stop "$unit_name"
  after_active=$(active_state)
  if [[ $after_active == true ]]; then
    echo 'The service remains active after stopping it.' >&2
    exit 1
  fi
  after_enabled=$(enabled_state)
  if [[ $after_enabled != "$before_enabled" ]]; then
    echo 'Stopping the service unexpectedly changed its boot startup.' >&2
    exit 1
  fi
  exit 0
fi
executable=$(realpath -e -- "$executable")
resources=$(realpath -e -- "$resources")
data_directory=$(realpath -e -- "$data_directory")
for value in "$executable" "$resources" "$data_directory"; do
  if [[ $value == *$'\n'* || $value == *$'\r'* ]]; then
    echo 'Resolved service paths must not contain line breaks.' >&2
    exit 2
  fi
  case "$value" in
    /tmp/*|/var/tmp/*|/run/*|*/.mount_*/*)
      echo 'Use a native installation or a persistent source checkout; temporary AppImage paths cannot start at boot.' >&2
      exit 2 ;;
  esac
done
if [[ ! -f $executable || ! -x $executable || ! -d $resources || ! -d $data_directory ]]; then
  echo 'The app executable, resource directory and data directory must remain available at boot.' >&2
  exit 2
fi
if [[ $(stat -c %u -- "$data_directory") != "$target_uid" ]]; then
  echo 'The application data directory must belong to the requesting user.' >&2
  exit 2
fi
# Quote a single systemd word. Percent specifiers and dollar substitution are
# escaped as well as quotes/backslashes; paths are never interpreted by a shell.
unit_word() {
  local escaped=$1
  escaped=${escaped//\\/\\\\}
  escaped=${escaped//\"/\\\"}
  escaped=${escaped//%/%%}
  if [[ ${2:-path} == exec ]]; then
    escaped=${escaped//\$/\$\$}
  fi
  printf '"%s"' "$escaped"
}
quoted_executable=$(unit_word "$executable" exec)
quoted_resources=$(unit_word "$resources" exec)
quoted_data=$(unit_word "$data_directory" exec)
mount_executable=$(unit_word "$executable")
mount_resources=$(unit_word "$resources")
mount_data=$(unit_word "$data_directory")
quoted_home=$(unit_word "HOME=$home_directory")
temporary="$transaction/new.service"
cat > "$temporary" <<UNIT
$managed_marker
[Unit]
Description=Llama Deck model runner for $username
After=network-online.target
Wants=network-online.target
RequiresMountsFor=$mount_executable $mount_resources $mount_data

[Service]
Type=simple
User=$target_uid
Environment=$quoted_home
ExecStart=$quoted_executable --headless --data-dir $quoted_data --resources $quoted_resources
Restart=on-failure
RestartSec=3
TimeoutStartSec=30
TimeoutStopSec=15
KillMode=control-group
UMask=0077
NoNewPrivileges=true
PrivateTmp=true
ProtectSystem=full

[Install]
WantedBy=multi-user.target
UNIT
# Stage a complete root-owned file before the atomic replacement. Ordinary
# mutation failures are returned only after a successful rollback; exit 75 means
# rollback was incomplete and the desktop must retain service ownership.
install -o root -g root -m 0644 -- "$temporary" "$transaction/staged.service"
mutating=true
mv -f -- "$transaction/staged.service" "$unit_path"
systemctl_safe daemon-reload
if [[ $mode == enable ]]; then
  systemctl_safe enable "$unit_name"
  systemctl_safe is-enabled --quiet "$unit_name"
  after_active=$(active_state)
  if [[ $after_active != "$before_active" ]]; then
    echo 'Changing boot startup unexpectedly changed the running service.' >&2
    exit 1
  fi
else
  # Starting the runner never changes whether it starts at boot. This also
  # creates a first-use unit for users who have not enabled pre-login startup.
  systemctl_safe start "$unit_name"
  after_active=$(active_state)
  if [[ $after_active != true ]]; then
    echo 'The service exited before startup completed.' >&2
    exit 1
  fi
  after_enabled=$(enabled_state)
  expected_enabled=$before_enabled
  if [[ $before_unit == false ]]; then expected_enabled=disabled; fi
  if [[ $after_enabled != "$expected_enabled" ]]; then
    echo 'Starting the service unexpectedly changed its boot startup.' >&2
    exit 1
  fi
fi
