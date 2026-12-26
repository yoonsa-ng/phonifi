#!/usr/bin/env bash
# Build PhoniFi for a Raspberry Pi, install it, restart it and check it.
# If a check fails, the previous build comes back.
#
#   PHONIQUITI_PI=user@host scripts/deploy-pi.sh             build and deploy
#   PHONIQUITI_PI=user@host scripts/deploy-pi.sh --no-build  deploy the last build
#   PHONIQUITI_PI=user@host scripts/deploy-pi.sh --rollback  restore the previous build
#
# The Pi needs key login, passwordless sudo, the phoniquiti user and
# /etc/phoniquiti/config.toml. PHONIQUITI_PORT is the port (default 8480).
# Its helpers for the internet speed test and the Wi-Fi scan (systemd/) come and
# go with it; they do nothing until the settings name them.
# This never touches the router or the settings. The history is copied before a
# new build may change its layout; going back uses the copy only if the previous
# build cannot read the history any more.
set -euo pipefail

PI="${PHONIQUITI_PI:?set PHONIQUITI_PI=user@host, the Pi to deploy to}"
PORT="${PHONIQUITI_PORT:-8480}"
TRIPLE=aarch64-unknown-linux-gnu
GLIBC=2.28 # older than any current Raspberry Pi OS
BIN="${CARGO_TARGET_DIR:-target}/$TRIPLE/release/phoniquiti"
BUILD=1 ROLLBACK=0
for a in "$@"; do
  case "$a" in
    --no-build) BUILD=0 ;;
    --rollback) ROLLBACK=1 ;;
    -h | --help) sed -n '2,14p' "$0"; exit 0 ;;
    *) echo "unknown option: $a" >&2; exit 2 ;;
  esac
done
cd "$(dirname "$0")/.."

# Runs on the Pi. Single-quoted: nothing in it is expanded here.
REMOTE_LIB='
bin=/usr/local/bin/phoniquiti
db=/var/lib/phoniquiti/phoniquiti.db
units=/etc/systemd/system
helpers="phoniquiti-speed phoniquiti-scan"
helper_files="phoniquiti-speed.path phoniquiti-speed.service phoniquiti-scan.path phoniquiti-scan.service"
# Beside each other, as the build itself. No copy: there was none before.
keep_helpers() {
  for f in $helper_files; do
    if [ -f $units/$f ]; then sudo cp -p $units/$f $units/$f.prev; else sudo rm -f $units/$f.prev; fi
  done
}
start_helpers() {
  sudo systemctl daemon-reload
  for h in $helpers; do
    [ -f $units/$h.path ] || continue
    sudo systemctl enable -q $h.path && sudo systemctl restart $h.path || echo "warning: $h.path does not start"
  done
}
restore_helpers() {
  for h in $helpers; do
    [ -f $units/$h.path ] || continue
    [ -f $units/$h.path.prev ] || sudo systemctl disable -q --now $h.path || true
    sudo systemctl stop $h.service || true
  done
  for f in $helper_files; do
    if [ -f $units/$f.prev ]; then
      sudo install -m 644 -o root -g root $units/$f.prev $units/$f
    else
      sudo rm -f $units/$f
    fi
  done
  start_helpers
}
# With the files SQLite keeps beside it. The service must be stopped.
copy_history() {
  sudo test -f "$1" || return 0
  for x in "" -wal -shm; do
    sudo rm -f "$2$x"
    if sudo test -f "$1$x"; then sudo cp -p "$1$x" "$2$x"; fi
  done
}
code() { curl -s -o /dev/null -w "%{http_code}" --max-time 5 "$@" || true; }
verify() {
  local want="$1" port="$2" ok=1 a h i addrs state=""
  sleep 3 # a crash loop shows up
  for i in $(seq 1 15); do [ "$(code "http://127.0.0.1:$port/health")" = 200 ] && break; sleep 1; done
  echo "service: $(systemctl is-active phoniquiti || true), restarts: $(systemctl show -p NRestarts --value phoniquiti)"
  systemctl is-active -q phoniquiti || ok=0
  [ "$(sha256sum $bin | cut -c1-64)" = "$want" ] || { echo "the installed file is not the one sent"; ok=0; }
  h=$(code "http://127.0.0.1:$port/health"); echo "health on 127.0.0.1: $h"; [ "$h" = 200 ] || ok=0
  addrs=$(ip -4 -o addr show scope global | awk "{print \$4}" | cut -d/ -f1 || true)
  for a in $addrs; do echo "health on $a: $(code "http://$a:$port/health")"; done
  h=$(code -H "Cf-Connecting-Ip: 203.0.113.9" "http://127.0.0.1:$port/api/state")
  echo "through a tunnel: $h (must be 421)"; [ "$h" = 421 ] || ok=0
  h=$(code -H "Host: attacker.example" "http://127.0.0.1:$port/api/state")
  echo "under a foreign name: $h (must be 421)"; [ "$h" = 421 ] || ok=0
  # Without these only the internet speed test and the Wi-Fi scan are missing.
  for h in $helpers; do echo "$h.path: $(systemctl is-active $h.path || true)"; done
  # The router may be off, so this only warns.
  for i in $(seq 1 15); do
    state=$(curl -s --max-time 5 "http://127.0.0.1:$port/api/state" || true)
    case "$state" in *"\"stale\":false"*) break ;; esac
    sleep 2
  done
  case "$state" in
    *"\"stale\":false"*) echo "router: answering" ;;
    *) echo "warning: no router data yet: $(printf "%s" "$state" | grep -o "\"error\":\"[^\"]*\"" || true)" ;;
  esac
  [ "$ok" = 1 ]
}
rollback() {
  [ -f $bin.prev ] || { echo "there is no previous build"; return 1; }
  echo "restoring the previous build"
  sudo install -m 755 -o root -g root $bin.prev $bin
  restore_helpers
  sudo systemctl restart phoniquiti
  if ! verify "$(sha256sum $bin.prev | cut -c1-64)" "$1"; then
    sudo test -f $db.prev || return 1
    echo "trying again with the history from before the update; the present one stays as $db.newer"
    sudo systemctl stop phoniquiti
    copy_history $db $db.newer
    copy_history $db.prev $db
    sudo systemctl reset-failed phoniquiti || true
    sudo systemctl start phoniquiti
    verify "$(sha256sum $bin.prev | cut -c1-64)" "$1" || return 1
  fi
  echo "the previous build is healthy"
}
'

if [ "$ROLLBACK" = 1 ]; then
  printf '%s\n' 'set -euo pipefail' "$REMOTE_LIB" 'rollback "$1"' | ssh "$PI" "bash -s -- $PORT"
  exit
fi

if [ "$BUILD" = 1 ]; then
  # cargo-zigbuild needs zig, on PATH or from the pip package "ziglang"
  if ! command -v zig > /dev/null 2>&1; then
    for py in python3 python; do
      d=$("$py" -c 'import os, ziglang; print(os.path.dirname(ziglang.__file__))' 2> /dev/null) || continue
      d=${d%$'\r'}
      command -v cygpath > /dev/null 2>&1 && d=$(cygpath -u "$d")
      [ -n "$d" ] && { export PATH="$d:$PATH"; break; }
    done
  fi
  command -v zig > /dev/null 2>&1 || { echo "zig not found: pip install --user ziglang"; exit 1; }
  # Messages about a crash name source files. Not where they are on this computer.
  native() { if command -v cygpath > /dev/null 2>&1; then cygpath -w "$1"; else printf '%s' "$1"; fi; }
  export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$(native "${CARGO_HOME:-$HOME/.cargo}")=cargo"$'\x1f'"--remap-path-prefix=$(native "$PWD")=phonifi"
  cargo zigbuild --release --locked --target "$TRIPLE.$GLIBC" --bin phoniquiti
fi
[ -f "$BIN" ] || { echo "no build at $BIN"; exit 1; }
SHA=$(sha256sum "$BIN" | cut -c1-64)
echo "built: ${SHA:0:16}"

DIR=$(ssh -n "$PI" 'mktemp -d /tmp/phoniquiti.XXXXXX')
case "$DIR" in /tmp/phoniquiti.??????) ;; *) echo "unexpected folder name from the Pi"; exit 1 ;; esac
trap 'ssh -n "$PI" "rm -rf -- $DIR" || true' EXIT
scp -q "$BIN" systemd/phoniquiti.service systemd/phoniquiti-{speed,scan}.{path,service} "$PI:$DIR/"

INSTALL='
port="$1" want="$2" dir="$3"
[ "$(sha256sum "$dir/phoniquiti" | cut -c1-64)" = "$want" ] || { echo "the upload is damaged"; exit 1; }
id phoniquiti > /dev/null 2>&1 || { echo "the phoniquiti user does not exist"; exit 1; }
chmod 755 "$dir" "$dir/phoniquiti"
# The new build must accept the settings before it replaces anything.
sudo -u phoniquiti "$dir/phoniquiti" --config /etc/phoniquiti/config.toml --check < /dev/null
if [ -f $bin ] && [ "$(sha256sum $bin | cut -c1-64)" != "$want" ]; then
  sudo cp -p $bin $bin.prev
  keep_helpers
  sudo systemctl stop phoniquiti || true
  copy_history $db $db.prev
fi
sudo install -m 755 -o root -g root "$dir/phoniquiti" $bin
sudo install -m 644 -o root -g root "$dir/phoniquiti.service" /etc/systemd/system/phoniquiti.service
for f in $helper_files; do sudo install -m 644 -o root -g root "$dir/$f" $units/$f; done
start_helpers
sudo systemctl enable -q phoniquiti
sudo systemctl restart phoniquiti
if verify "$want" "$port"; then
  echo "DEPLOYED $($bin --version)"
else
  echo "A CHECK FAILED"
  sudo journalctl -u phoniquiti -n 20 --no-pager || true
  rollback "$port" || true
  exit 1
fi
'
printf '%s\n' 'set -euo pipefail' "$REMOTE_LIB" "$INSTALL" | ssh "$PI" "bash -s -- $PORT $SHA $DIR"
