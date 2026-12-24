#!/usr/bin/env bash
# Run before every push: fails if the repo holds anything from a real network.
#
#   scripts/check-private.sh             every tracked file
#   scripts/check-private.sh --history   every line ever added, in any commit,
#                                        and every commit message
#
# PHONIQUITI_DENY names a file outside the repo with one string per line that
# must never appear: your addresses, device names, Wi-Fi names, serials.
# Without it only the general rules below are checked, and the script says so.
#
# Allowed addresses: MACs for documentation (00:00:5e:00:53:xx, also with the
# private bit, 02 or 06) and IPs in 192.168.50.x, 192.168.1.x and the
# documentation ranges.
#
# Nobody but you can read a picture: look at each one. Here they are only
# refused if they carry hidden text or camera data.
set -uo pipefail
cd "$(git rev-parse --show-toplevel)" || exit 2

tmp=$(mktemp)
trap 'rm -f "$tmp"' EXIT
mode=files
if [ "${1:-}" = "--history" ]; then
  mode=history
  { git log --all --format='%h message | %an %ae %B'; git log --all -p --no-color --format='@@commit %h' | awk '
    /^@@commit / { c = $2; next }
    /^\+\+\+ b\// { f = substr($0, 7); next }
    /^\+/ && !/^\+\+\+/ && f != "Cargo.lock" { print c " " f " | " substr($0, 2) }'; } > "$tmp"
else
  git ls-files -z | grep -zvE '^Cargo\.lock$|\.png$' | xargs -0 awk '{ print FILENAME " line " FNR " | " $0 }' > "$tmp"
fi

bad=0
report() { # $1 title, $2 offending lines
  [ -n "$2" ] || return 0
  echo "FAIL: $1"
  printf '%s\n' "$2" | cut -c1-200 | head -30 | sed 's/^/  /'
  bad=1
}

macs=$(awk '{ rest = tolower($0)
  while (match(rest, /([0-9a-f][0-9a-f][:-])([0-9a-f][0-9a-f][:-])([0-9a-f][0-9a-f][:-])([0-9a-f][0-9a-f][:-])([0-9a-f][0-9a-f][:-])[0-9a-f][0-9a-f]/)) {
    m = substr(rest, RSTART, 17); gsub(/-/, ":", m); rest = substr(rest, RSTART + 17)
    if (m !~ /^0[026]:00:5e:00:53:/ && m !~ /^(aa:bb:cc:dd:ee:ff|00:00:00:00:00:00|ff:ff:ff:ff:ff:ff)$/) { print; next }
  } }' "$tmp")
report "MAC addresses outside the documentation range" "$macs"

ips=$(grep -E '(^|[^0-9.])10\.0\.[01]\.[0-9]+|(^|[^0-9.])192\.168\.[0-9]+\.[0-9]+|(^|[^0-9.])100\.(6[4-9]|[7-9][0-9]|1[01][0-9]|12[0-7])\.[0-9]+\.[0-9]+' "$tmp" |
  sed -E 's/192\.168\.(50|1)\.[0-9]+//g; s/192\.168\.0\.0//g; s/100\.64\.0\.0//g; s/100\.127\.255\.25[0-9]//g; s/10\.0\.0\.0\/8//g' |
  grep -E '(^|[^0-9.])10\.0\.[01]\.[0-9]+|192\.168\.[0-9]+\.[0-9]+|(^|[^0-9.])100\.(6[4-9]|[7-9][0-9]|1[01][0-9]|12[0-7])\.[0-9]+\.[0-9]+')
# These two test the address rules themselves. The private list still covers them.
ips=$(printf '%s' "$ips" | grep -vE '^([0-9a-f]+ )?(src/netguard|tests/api_http)\.rs ')
report "home or VPN addresses that look real" "$ips"

report "private keys or tokens" "$(grep -E -- '-----BEGIN [A-Z ]*PRIVATE KEY-----|(^|[^A-Za-z0-9])(sk-[A-Za-z0-9_-]{20,}|gh[pousr]_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{30,})|ssh-(ed25519|rsa) AAAA[A-Za-z0-9+/]{40,}' "$tmp")"

report "personal folders" "$(grep -E '[A-Za-z]:\\Users\\|/c/Users/|/home/[a-z][a-z0-9_-]+/|/Users/[A-Za-z]' "$tmp" | grep -vE '^([0-9a-f]+ )?scripts/check-private\.sh ')"

if [ "$mode" = files ]; then
  report "pictures with hidden text" "$(git ls-files -z '*.png' | xargs -0 -r grep -alE 'tEXt|zTXt|iTXt|eXIf')"
  report "pictures that are not PNG" "$(git ls-files | grep -iE '\.(jpe?g|gif|webp|heic|bmp|tiff?)$')"
fi

report "email addresses" "$(grep -E '[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}' "$tmp" | grep -vE 'noreply@anthropic\.com|@example\.(invalid|com)|@[a-z.]*\.(invalid|example)')"

if [ -n "${PHONIQUITI_DENY:-}" ]; then
  [ -r "$PHONIQUITI_DENY" ] || { echo "cannot read $PHONIQUITI_DENY"; exit 2; }
  list=$(tr -d '\r' < "$PHONIQUITI_DENY" | grep -vE '^[[:space:]]*(#|$)')
  [ -n "$list" ] || { echo "$PHONIQUITI_DENY is empty"; exit 2; }
  report "entries from your private list" "$(printf '%s\n' "$list" | grep -iFf - "$tmp")"
else
  echo "note: PHONIQUITI_DENY is not set, so your own names were not checked"
fi

[ "$bad" = 0 ] && echo "check-private ($mode): clean"
exit "$bad"
