#!/usr/bin/env bash
# Opens the System Monitor dashboard in its own window (Linux, macOS).
#
#   ./starter-electron.sh           set up what is missing, then open the window
#   ./starter-electron.sh --check   only set up
#
# Needs Node.js 22.12 or newer, and Rust to build the monitor. Without Rust, an
# installed system-monitor is used. SYSTEM_MONITOR_PROGRAM names another one.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"

check=0
case "${1:-}" in
  "") ;;
  --check) check=1 ;;
  -h|--help) sed -n '2,8s/^# \{0,1\}//p' "$0"; exit 0 ;;
  *) echo "Unknown option: $1 (see --help)" >&2; exit 2 ;;
esac
die() { echo "Error: $*" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }

have node && have npm || die "Node.js is missing. Install version 22.12 or newer from https://nodejs.org"
node -e "const [a, b] = process.versions.node.split('.').map(Number); process.exit(a > 22 || (a === 22 && b >= 12) ? 0 : 1)" ||
   die "Node.js $(node --version) is too old. Install version 22.12 or newer from https://nodejs.org"

program="${SYSTEM_MONITOR_PROGRAM:-}"
if [ -z "$program" ]; then
  if have cargo; then
    echo "Building System Monitor; the first time takes some minutes ..."
    cargo build --release --locked
    program="${CARGO_TARGET_DIR:-target}/release/system-monitor"
  else
    program="$(command -v system-monitor)" || die "Install Rust from https://rustup.rs, or System Monitor itself"
  fi
fi
[ -x "$program" ] || die "$program is not a program"
case "$program" in /*) ;; *) program="$PWD/$program" ;; esac

window=packaging/electron
if [ ! -e "$window/node_modules/.bin/electron" ] || [ "$window/package-lock.json" -nt "$window/node_modules" ]; then
  npm --prefix "$window" ci
fi
if [ ! -d "$window/node_modules/electron/dist" ]; then
  echo "Getting Electron (about 120 MB) ..."
  node "$window/node_modules/electron/install.js"
fi
if [ "$check" = 1 ]; then echo "Everything is ready."; exit 0; fi

options=()
if [ "$(uname -s)" = Linux ]; then
  # Chromium's sandbox needs user namespaces, which some systems forbid, or a helper that root owns.
  helper="$window/node_modules/electron/dist/chrome-sandbox"
  forbidden="$(cat /proc/sys/kernel/apparmor_restrict_unprivileged_userns 2>/dev/null || echo 0)"
  allowed="$(cat /proc/sys/kernel/unprivileged_userns_clone 2>/dev/null || echo 1)"
  if { [ "$forbidden" = 1 ] || [ "$allowed" = 0 ]; } && [ "$(stat -Lc '%u %a' "$helper" 2>/dev/null)" != "0 4755" ]; then
    echo "Note: this system does not allow Chromium's sandbox, so the window runs without it."
    echo "It only shows the dashboard. To have the sandbox, on a drive with Linux file rights:"
    echo "  sudo chown root:root $helper && sudo chmod 4755 $helper"
    options+=(--no-sandbox)
  fi
fi
unset ELECTRON_RUN_AS_NODE
export SYSTEM_MONITOR_PROGRAM="$program"
exec "$window/node_modules/.bin/electron" "$window" ${options[@]+"${options[@]}"}
