#!/usr/bin/env bash
set -euo pipefail

# Called through pkexec by the desktop application. The runner always uses the
# requesting normal account; no model or application binary runs as root.
if [[ $# -ne 5 ]]; then
  echo 'Expected enable|disable, numeric UID, executable, resources and data directory.' >&2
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
if [[ $mode != enable && $mode != disable ]]; then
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
if [[ $mode == disable ]]; then
  systemctl disable --now "$unit_name"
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
temporary=$(mktemp /etc/systemd/system/.llama-deck-unit.XXXXXX)
trap 'rm -f -- "$temporary"' EXIT
cat > "$temporary" <<UNIT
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
TimeoutStopSec=15
KillMode=control-group
UMask=0077
NoNewPrivileges=true
PrivateTmp=true
ProtectSystem=full

[Install]
WantedBy=multi-user.target
UNIT
install -o root -g root -m 0644 -- "$temporary" "$unit_path"
systemctl daemon-reload
systemctl enable --now "$unit_name"
