#!/bin/sh
# Tests router/phoniquiti-gate against fake router tools and files:
#
#     sh tests/gate_test.sh
#
# Runs once in each of sh, dash and busybox sh that this machine has. Nothing
# real is ever called: the copy under test finds only the fakes.
set -u
here=$(cd "$(dirname "$0")/.." && pwd)
gate=$here/router/phoniquiti-gate
fixture=$here/tests/fixtures/poll-normal.txt
T=$(mktemp -d) || exit 1
trap 'rm -rf "$T"' EXIT
NL='
'
TAB='	'
net=$T/root/sys/class/net
zones=$T/root/sys/class/thermal
mkdir -p "$net/br-lan" "$net/brwan/brif/eth5" "$zones" "$T/bin" "$T/evil" "$T/data" "$T/root/proc" "$T/root/usr/sbin" "$T/root/tmp/netscan" \
    "$T/root/tmp/soapclient/link_rate" "$T/root/tmp/log/soapclient"

sed -e "s|^ROOT=\$|ROOT='$T/root'|" -e "s|^PATH=/usr/sbin:/usr/bin:/sbin:/bin\$|PATH='$T/bin'|" "$gate" >"$T/gate"
if [ "$(grep -c "^ROOT='$T/root'\$" "$T/gate")" != 1 ] || [ "$(grep -c "^PATH='$T/bin'\$" "$T/gate")" != 1 ] ||
    [ "$(grep -c '^ *\(ROOT\|PATH\)=' "$T/gate")" != 2 ]; then
    echo "cannot point the script at the fakes, so nothing was run"
    exit 1
fi

passed=0
failed=0
good() { passed=$((passed + 1)); }
bad() {
    failed=$((failed + 1))
    printf 'FAILED (%s): %s\n' "$shell" "$1"
}
# is <what> <got> <wanted>
is() {
    if [ "$2" = "$3" ]; then good; else bad "$1$NL  got:    $2$NL  wanted: $3"; fi
}

# ---------------------------------------------------------------------------
# The fakes. Every one logs its arguments, each in <>.
# ---------------------------------------------------------------------------

# The body of a section of the sample poll.
section() {
    awk -v want="@@$1" '/^@@/ { on = ($0 == want || index($0, want " ") == 1); next } on' "$fixture"
}

fake() { # <path>, body on stdin
    {
        printf '#!/bin/sh\nPATH=/usr/bin:/bin\nT=%s\n' "'$T'"
        printf 'line=%s; for a in "$@"; do line="$line <$a>"; done; printf "%%s\\n" "$line" >>"$T/log"\n' "${1##*/}"
        cat
    } >"$1"
    chmod +x "$1"
}

for tool in awk date grep sleep tail tr; do
    for dir in /bin /usr/bin; do
        [ ! -x "$dir/$tool" ] || printf '#!/bin/sh\nexec %s "$@"\n' "$dir/$tool" >"$T/bin/$tool"
    done
    chmod +x "$T/bin/$tool" || exit 1
done

for radio in ath0 ath1 ath11 ath2; do
    section "sta $radio" | awk '{ print } /SNR/ {
        print "\t RSSI is combined over chains in dBm"; print " Minimum Tx Power\t\t: 5"; print " HT Capability\t\t\t: Yes" }' \
        >"$T/data/sta.$radio"
    section "radio $radio" >"$T/data/radio.$radio"
done
for mac in 00:00:5e:00:53:21 02:00:5e:00:53:31 02:00:5e:00:53:71 00:00:5e:00:53:41 06:00:5e:00:53:13; do
    {
        echo "Node Level Stats: $mac (under VAP \"SECRET\")"
        echo "Tx Data Packets                 = 1234"
        section "ap $mac"
        echo "Rx Data Packets (SECRET)        = 1"
        echo "Last Packet Error Rate(PER)     = 0"
    } >"$T/data/ap.$(echo "$mac" | tr : -)"
done

fake "$T/bin/wlanconfig" <<'E'
[ "$2 $3" != "list sta" ] || cat "$T/data/sta.$1"
[ "$2 $3" != "list ap" ] || cat "$T/data/heard.$1"
[ "$2 $3" != "list chan" ] || cat "$T/data/offer.$1"
E
fake "$T/bin/apstats" <<'E'
[ "$1 $2" != "-s -m" ] || cat "$T/data/ap.$(echo "$3" | tr : -)"
[ "$1 $2" != "-r -i" ] || cat "$T/data/air.$3"
E
fake "$T/bin/brctl" <<'E'
[ "$1 $2" = "showmacs br-lan" ] && cat "$T/data/macs"
E
# Each chip's radio stats, and the networks heard: those of the Orbi units,
# which do not count, and others under names that could mislead.
for chip in wifi1:ath1 wifi0:ath0 wifi2:ath2; do
    set -- $(section "air ${chip%:*}")
    printf '%s\n' "Radio Level Stats: SECRET" "Tx Data Packets                 = 99" \
        "Self BSS chan util              = $1" "OBSS chan util                  = $2" >"$T/data/air.${chip%:*}"
    {
        echo "SSID                            BSSID              CHAN RATE  S:N     INT CAPS"
        echo "SECRET home                     06:00:5e:00:53:02    6  54M  -40:-95  100 EPs  WPS ATH"
        echo "                                02:00:5e:00:53:14    6  54M  -40:-95  100 EPs"
        n=$3
        while [ "$n" -gt 0 ]; do
            echo "SECRET 12:34 = 00:11:22:33:44:5$n x  0$n:00:5E:00:63:4$n    6  54M  -80:-95  100 EPs  RSN"
            n=$((n - 1))
        done
    } >"$T/data/heard.${chip#*:}"
done
fake "$T/bin/iwconfig" <<'E'
read -r f <"$T/data/radio.$1" || exit 1
echo "$1      IEEE 802.11axa  ESSID:\"SECRET Frequency:3.999 wifi\"  Nickname:\"SECRET\""
echo "          Mode:Master  Frequency:$f GHz  Access Point: 00:00:5E:00:53:02"
echo "          Bit Rate:2.4019 Gb/s   Tx-Power:30 dBm"
echo "          Encryption key:5EC2-SECRET-5EC2 [2]   Security mode:open"
E
fake "$T/bin/config" <<'E'
if [ "$1" = get ] && [ -f "$T/data/$2" ]; then cat "$T/data/$2"; else echo; fi
E
fake "$T/bin/ip" <<'E'
if [ "$1 $2" = "link set" ]; then
    [ ! -e "$T/data/ip-fails" ] || exit 2
    flags=$T/root/sys/class/net/$3/flags
    if [ "$4" = up ]; then echo 0x1003 >"$flags"; else echo 0x1002 >"$flags"; fi
else
    [ -f "$T/data/routes" ] && cat "$T/data/routes"
fi
E
fake "$T/bin/ping" <<'E'
echo "PING $3 ($3): 56 data bytes"
if [ -f "$T/data/pong.$3" ]; then
    cat "$T/data/pong.$3"
    printf '\n--- %s ping statistics ---\n1 packets transmitted, 1 packets received, 0%% packet loss\n' "$3"
else
    exit 1
fi
E
fake "$T/bin/free" <<'E'
echo "             total         used         free       shared      buffers       cached"
cat "$T/data/mem"
echo "-/+ buffers/cache:     344208     546352"
echo "Swap:            0          0          0"
E
fake "$T/root/usr/sbin/soapclient" <<'E'
[ ! -f "$T/data/soap-fails" ]
E
fake "$T/bin/iwpriv" <<'E'
[ "$2" != get_maccmd ] || printf '%s      get_maccmd:%s  \n' "$1" "$(cat "$T/data/maccmd.$1")"
[ "$2" = doth_chanswitch ] || exit 0
[ ! -e "$T/data/csa-fails" ] || exit 1
[ ! -e "$T/data/csa-hangs" ] || exit 0
if [ "$3" -gt 14 ]; then mhz=$((5000 + 5 * $3)); else mhz=$((2407 + 5 * $3)); fi
# As the router writes it: 5.24, not 5.240.
echo "$mhz" | sed 's/^\(.\)/\1./; s/0*$//' >"$T/data/radio.$1"
E
fake "$T/bin/ledcontrol" </dev/null
# A bridge filter with a memory: a file of rules for each chain, and its policy.
fake "$T/bin/ebtables" <<'E'
eb=$T/data/eb
[ ! -e "$T/data/eb-fails" ] || exit 255
what=$1
chain=${2-}
if [ "$what" = -L ]; then
    echo "Bridge table: filter"
    for chain in INPUT FORWARD OUTPUT GUEST PHONIQUITI; do
        [ -f "$eb/$chain" ] || continue
        printf '\nBridge chain: %s, entries: %s, policy: %s\n' "$chain" "$(grep -c . "$eb/$chain")" "$(cat "$eb/$chain.policy")"
        cat "$eb/$chain"
    done
    exit 0
fi
if [ "$what" = -N ]; then
    [ ! -f "$eb/$chain" ] || exit 255
    if [ "${3-}" = -P ]; then echo "$4"; else echo ACCEPT; fi >"$eb/$chain.policy"
    : >"$eb/$chain"
    exit 0
fi
[ -f "$eb/$chain" ] || exit 255
if [ "$what" = -P ]; then
    echo "$3" >"$eb/$chain.policy"
    exit 0
fi
shift 2
# It prints addresses without leading zeros, and a space at the end.
rule=$(echo "$* " | sed -E 's/([ :])0([0-9a-f])/\1\2/g')
case $what in
    -A) [ -e "$T/data/eb-forgets" ] || echo "$rule" >>"$eb/$chain" ;;
    -I) { echo "$rule"; cat "$eb/$chain"; } >"$eb/new" && cp "$eb/new" "$eb/$chain" ;;
    -D)
        grep -qxF -e "$rule" "$eb/$chain" || exit 255
        awk -v rule="$rule" '$0 == rule && !gone { gone = 1; next } { print }' "$eb/$chain" >"$eb/new" && cp "$eb/new" "$eb/$chain"
        ;;
    *) exit 255 ;;
esac
E
fake "$T/bin/reboot" </dev/null
for tool in reboot soapclient iwpriv ping config wlanconfig awk tr ebtables ledcontrol; do
    fake "$T/evil/$tool" <<'E'
echo EVIL >>"$T/log"
E
done

# The jacks as Linux knows them: eth1 to eth4 at home, eth5 to the internet.
jacks() {
    echo Orbipro6 >"$T/root/tmp/orbi_project"
    echo 00:00:5e:00:53:01 >"$net/br-lan/address"
    for n in 1 2 3 4 5; do
        eth=$net/eth$n
        mkdir -p "$eth/statistics"
        set -- $(section ports | sed -n "${n}p")
        [ "$3" = 0 ] && echo 0 >"$eth/carrier" || echo 1 >"$eth/carrier"
        # Without a cable it names some speed all the same.
        [ "$3" = 0 ] && echo 10 >"$eth/speed" || echo "$3" >"$eth/speed"
        echo "$4" >"$eth/statistics/rx_bytes"
        echo "$5" >"$eth/statistics/tx_bytes"
        [ "$n" = 5 ] || { mkdir -p "$eth/brport" && echo "0x$n" >"$eth/brport/port_no"; }
        echo 0x1003 >"$eth/flags"
        echo "00:00:5e:00:53:0$n" >"$eth/address"
    done
    {
        echo "port no	mac addr		is local?	ageing timer"
        echo "  1	00:00:5e:00:53:01	yes		   0.00"
        section jacks | awk '{ print "  " $2 - 1 "\t" $1 "\tno\t\t   1.08" }'
        echo "  8	00:00:5e:00:53:51	no		   0.03"
    } >"$T/data/macs"
    n=0
    for zone in "pa_therm1 506" "tsens_tz_sensor4 61" "tsens_tz_sensor5 $(section heat)" "tsens_tz_sensor6 x"; do
        mkdir -p "$zones/thermal_zone$n"
        echo "${zone% *}" >"$zones/thermal_zone$n/type"
        echo "${zone#* }" >"$zones/thermal_zone$n/temp"
        n=$((n + 1))
    done
}

# Lights, jacks and the bridge's filter as after a start: nothing switched off,
# and NETGEAR's own rules.
all_on() {
    rm -rf "$T/data/eb" "$T/data/"*-fails "$T/data/eb-forgets" "$T/root/tmp/led_state" "$T/root/sys/kernel"
    mkdir -p "$T/data/eb"
    for chain in INPUT FORWARD OUTPUT GUEST; do
        echo ACCEPT >"$T/data/eb/$chain.policy"
        : >"$T/data/eb/$chain"
    done
    echo RETURN >"$T/data/eb/GUEST.policy"
    for chain in INPUT FORWARD; do
        printf '%s \n' "-p IPv4 --ip-proto tcp --ip-dport 14000:15000 -j ACCEPT" \
            "-p IPv4 --ip-proto tcp --ip-sport 14000:15000 -j ACCEPT" "-j GUEST" >"$T/data/eb/$chain"
    done
    for radio in ath0 ath1 ath11 ath2; do
        echo 2 >"$T/data/maccmd.$radio"
        section "radio $radio" >"$T/data/radio.$radio"
    done
    offer ath1 "$(section 'channels wifi1')"
    offer ath11 "$(section 'channels wifi1')"
    offer ath0 "$(section 'channels wifi0')"
    offer ath2 "100 136 104 140 108 144 112 149 116 153 120 157 124 161 128 165 132"
}

# offer <radio> <channels>: as wlanconfig lists them, two to a line. A star
# marks those with radar.
offer() {
    echo "$2" | awk '{
        for (i = 1; i <= NF; i++) {
            mhz = $i > 14 ? 5000 + 5 * $i : 2407 + 5 * $i
            printf "Channel %3d : %d %s Mhz 11na C CU V VU V80- 42 H HU H80- 42     ", $i, mhz, ($i > 48 && $i < 149 ? "*~" : "  ")
            if (i % 2 == 0 || i == NF) print ""
        }
        print ""
        print "V80_80 capable. Pri20: Any V80 pri20 above."
    }' >"$T/data/offer.$1"
}

# What the sample poll says is switched off.
some_off() {
    echo 0 >"$T/root/tmp/led_state"
    echo 0x1002 >"$net/eth4/flags"
    echo RETURN >"$T/data/eb/PHONIQUITI.policy"
    printf '%s \n' "-s 2:0:5e:0:53:81 -j DROP" "-d 2:0:5e:0:53:81 -j DROP" >"$T/data/eb/PHONIQUITI"
    for chain in INPUT FORWARD OUTPUT; do on_top "$chain" "-j PHONIQUITI "; done
}
on_top() {
    { echo "$2"; cat "$T/data/eb/$1"; } >"$T/data/eb/new"
    cp "$T/data/eb/new" "$T/data/eb/$1"
}

# The router's files, as the sample poll shows them plus what must stay there.
normal_router() {
    jacks
    all_on
    rm -f "$T/data/satellite"* "$T/data/soap-fails" "$T/data/pong."*
    section sys | sed -n 1p >"$T/root/proc/uptime"
    section sys | sed -n 2p >"$T/root/proc/loadavg"
    section sys | sed -n 3p >"$T/root/proc/stat"
    echo "cpu0 1 2 3 4 5 6 7 0 0 0" >>"$T/root/proc/stat"
    section sys | sed -n 4p >"$T/data/mem"
    printf '203.0.113.0/24 dev brwan  src 203.0.113.7\ndefault via 203.0.113.1 dev brwan\n' >"$T/data/routes"
    {
        section topology | sed 's/$/:SECRET-NAME:key=SECRET/'
        echo "NORMAL:AP:wifi0:ath0.20:SECRET"
        echo "SECRET:AP:wifi0:ath7:x"
        echo "NORMAL:AP:SECRET:ath7:x"
    } >"$T/root/tmp/wifi_topology"
    section "satellite 1" | sed 's/ SXS80 / SXS80 5SECRET00001A /' >"$T/data/satellite1"
    section satping >"$T/data/pong.192.168.50.24"
    section satdevices >"$T/root/tmp/netscan/satellite_attached_dev"
    section linkrate >"$T/root/tmp/soapclient/link_rate/00:00:5E:00:53:10"
    section devices | awk '
        { print }
        /{/ { print "        \"SerialNumber\": \"SECRET\","; print "        \"Speed\": 12," }
        /"DeviceIP"/ { print "        \"PublicIP\": \"SECRET\"," }' |
        sed 's/\("ConnAPMac": .*\)/\1,\n        "Owner": "SECRET"/' >"$T/root/tmp/netscan/attach_online_device"
    section leases | sed 's/$/;SECRET;1/' >"$T/root/tmp/udhcpd_clients"
    echo "SECRET;SECRET;SECRET" >>"$T/root/tmp/udhcpd_clients"
    {
        section satlog
        echo "{2026-01-14 04:02:24}[agent.c:99] config SECRET satellite list"
    } >"$T/root/tmp/log/soapclient/soap_agent"
    TZ=UTC0 touch -t 202601150119.50 "$T/root/tmp/netscan/satellite_attached_dev"
    TZ=UTC0 touch -t 202601150110.00 "$T/root/tmp/soapclient/link_rate/00:00:5E:00:53:10"
    TZ=UTC0 touch -t 202601150105.00 "$T/root/tmp/netscan/attach_online_device"
}

# run <request>: fills $T/out, $T/err, $T/log and $code
run() {
    : >"$T/log"
    SSH_ORIGINAL_COMMAND=$1 SSH_CONNECTION=$connection SSH_CLIENT=$client $shell "$T/gate" >"$T/out" 2>"$T/err" </dev/null
    code=$?
}
connection=
client=
out() { cat "$T/out"; }
calls() { grep -E "^($1)" "$T/log" | sort; }
part() { awk -v want="@@$1" '/^@@/ { on = ($0 == want || index($0, want " ") == 1) } on' "$T/out"; }
# One line per section, in a fixed order: the order in the text is free.
sorted() {
    awk '/^@@/ { if (s != "") print s; s = $0; next } { s = s "~" $0 } END { print s }' "$1" | sort
}

# ---------------------------------------------------------------------------
# poll
# ---------------------------------------------------------------------------

# Everything that could change something on the router.
CHANGES='soapclient|iwpriv <[a-z0-9]*> <[^g]|reboot|ledcontrol|ip <link>|ebtables <-[^L]'

test_poll() {
    normal_router
    some_off
    run poll
    is "poll's exit code" "$code" 0
    is "poll's stderr" "$(cat "$T/err")" ""
    # Others may read this line, but it says nothing the poller can use.
    sed '/check satellite connection/d' "$fixture" >"$T/wanted"
    sorted "$T/wanted" >"$T/wanted.sorted"
    sorted "$T/out" >"$T/out.sorted"
    if cmp -s "$T/wanted.sorted" "$T/out.sorted"; then good; else
        bad "poll does not look like the sample:"
        diff "$T/wanted.sorted" "$T/out.sorted" | cut -c1-300
    fi
    is "first line" "$(sed -n 1p "$T/out")" "@@phoniquiti 1"
    is "last line" "$(tail -n 1 "$T/out")" "@@end"
    for secret in SECRET 203.0.113 5EC2 ath0.20 ath7; do
        is "$secret in the poll" "$(grep -c -e "$secret" "$T/out")" 0
    done
    is "apstats calls" "$(calls 'apstats <-s>' | wc -l | tr -d ' ')" 5
    is "air calls" "$(calls 'apstats <-r>|wlanconfig <[a-z0-9]*> <list> <ap>' | wc -l | tr -d ' ')" 6
    is "config calls" "$(calls config)" "config <get> <satellite1>${NL}config <get> <satellite2>"
    is "ping calls" "$(calls ping)" "ping <-c1> <-W1> <192.168.50.24>"
    is "poll changes nothing" "$(calls 'soapclient|iwpriv|reboot')" ""
    is "poll switches nothing" "$(calls "$CHANGES")" ""
    is "ebtables calls" "$(calls ebtables)" "ebtables <-L>"

    # The caller's environment changes nothing.
    cp "$T/out.sorted" "$T/before"
    : >"$T/log"
    env ROOT=/nowhere PATH="$T/evil:$PATH" IFS=0 MAC='*' x='*' NL=x WS=x normal=ath9 stations=x ENV="$T/evil/reboot" \
        SSH_ORIGINAL_COMMAND=poll $shell "$T/gate" >"$T/out" 2>"$T/err"
    sorted "$T/out" >"$T/out.sorted"
    if cmp -s "$T/before" "$T/out.sorted"; then good; else bad "the environment changed the poll"; fi
    is "tools of the caller" "$(grep -c EVIL "$T/log")" 0
}

test_poll_oddities() {
    # A satellite's serial number is dropped wherever it stands, and fields of
    # unknown shape are hidden without moving the others.
    normal_router
    sane="00:00:5E:00:53:10 192.168.50.24 SXS80 -52 V4.3.3.200 0 00:00:5E:00:53:01 5GHz 2"
    for record in "00:00:5E:00:53:10 192.168.50.24 5SECRET00001A SXS80 -52 V4.3.3.200 0 00:00:5E:00:53:01 5GHz 2" \
        "$sane 5SECRET00001A"; do
        echo "$record" >"$T/data/satellite1"
        run poll
        is "record without serial number" "$(part 'satellite 1')" "@@satellite 1$NL$sane"
    done
    echo "00:00:5E:00:53:10 192.168.50.24 (SECRET) -100 SN-SECRET-9 0 None 2.4GHz 0" >"$T/data/satellite1"
    run poll
    is "unknown shapes" "$(part 'satellite 1')" \
        "@@satellite 1${NL}00:00:5E:00:53:10 192.168.50.24 ? -100 ? 0 None 2.4GHz 0"

    # Several satellites: one gone, one with a broken address, none after a gap.
    normal_router
    echo "00:00:5E:00:53:90 192.168.50.25 SXS80 -100 V4.3.3.200 0 None 5GHz 0" >"$T/data/satellite2"
    echo "00:00:5E:00:53:B0 192.168.50.256 SXS80 -60 V4.3.3.200 0 00:00:5E:00:53:01 5GHz 2" >"$T/data/satellite3"
    echo "00:00:5E:00:53:D0 192.168.50.27 SXS80 -60 V4.3.3.200 0 00:00:5E:00:53:01 5GHz 2" >"$T/data/satellite5"
    run poll
    is "satellites" "$(grep '^@@satellite ' "$T/out" | tr '\n' ,)" "@@satellite 1,@@satellite 2,@@satellite 3,"
    is "no answer" "$(part 'satping 00:00:5E:00:53:90')" "@@satping 00:00:5E:00:53:90"
    is "answer" "$(part 'satping 00:00:5E:00:53:10')" "@@satping 00:00:5E:00:53:10$NL$(section satping)"
    is "pings" "$(calls ping | tr '\n' ,)" "ping <-c1> <-W1> <192.168.50.24>,ping <-c1> <-W1> <192.168.50.25>,"
    for n in 1 2 3 4 5 6 7 8 9; do echo "00:00:5E:00:53:${n}0 none SXS80" >"$T/data/satellite$n"; done
    run poll
    is "at most eight satellites" "$(grep -c '^@@satellite ' "$T/out")" 8

    # A device list on one line, with awkward names and a break in one.
    normal_router
    printf '%s\n%s' '{"n":2,"list":[{"Key":"SECRET","DeviceMAC":"02:00:5E:00:53:A1","DeviceName":"a } b, \"c\" \\","X":1},{"DeviceName":"line' \
        '@@end","Tags":["SECRET","DeviceIP"],"DeviceMAC":"02:00:5E:00:53:A2"},{"DeviceName":"SECRET"}]}' \
        >"$T/root/tmp/netscan/attach_online_device"
    run poll
    is "compact device list" "$(part devices | sed 1d)" '[
    {
        "DeviceMAC": "02:00:5E:00:53:A1",
        "DeviceName": "a } b, '"'c'"' /"
    },
    {
        "DeviceName": "line @@end",
        "DeviceMAC": "02:00:5E:00:53:A2"
    }
]'

    # Only drops and returns count towards the 20 lines.
    normal_router
    log=$T/root/tmp/log/soapclient/soap_agent
    : >"$log"
    for n in 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24; do
        echo "{2026-01-14 03:$n:00}[agent.c:416] satellite 00:00:5E:00:53:10 disconnect"
        echo "{2026-01-14 03:$n:10}[agent.c:393] check satellite connection: 192.168.50.24 disconnected"
        echo "{2026-01-14 03:$n:30}[agent.c:544] satellite 00:00:5E:00:53:10 reconnect"
    done >"$log"
    run poll
    is "log lines" "$(part satlog | wc -l | tr -d ' ')" 21
    is "oldest log line" "$(part satlog | sed -n 2p | cut -c1-21)" "{2026-01-14 03:15:00}"

    # Another model: Linux's own numbers, and a jack without a link.
    normal_router
    echo Orbipro_other >"$T/root/tmp/orbi_project"
    echo 0 >"$net/eth5/carrier"
    rm -r "$net/eth4"
    run poll
    is "jacks of another model" "$(part ports | cut -d' ' -f1-3 | tr '\n' ,)" "@@ports,1 lan 0,2 lan 1000,3 lan 100,5 wan 0,"
    rm -r "$net/eth2/carrier" "$net/eth2/statistics" "$zones/thermal_zone2" "$T/data/air.wifi0"
    echo "SECRET" >"$net/eth3/speed"
    run poll
    is "unreadable jacks" "$(part ports | cut -d' ' -f1-4 | tr '\n' ,)" \
        "@@ports,1 lan 0 0,2 lan 0 0,3 lan 0 4567890,5 wan 0 4712345678,"
    is "the next hottest place" "$(part heat | tr '\n' ,)" "@@heat,61,"
    is "air without numbers" "$(part 'air wifi0' | tr '\n' ,)" "@@air wifi0,- - 1,"
    section "air wifi0" | awk '{ print "Self BSS chan util = " $1; print "OBSS chan util = " $2 }' >"$T/data/air.wifi0"

    # The other way to name a link rate file.
    normal_router
    rm -f "$T/root/tmp/soapclient/link_rate/"*
    printf '00:00:5E:00:53:52 1000 1000 SECRET\nSECRET 1 2\n00:00:5E:00:53:51 100 100' \
        >"$T/root/tmp/soapclient/link_rate/00005E005310"
    echo "00:00:5E:00:53:52 1 1" >"$T/root/tmp/soapclient/link_rate/SECRET"
    run poll
    is "link rates" "$(part linkrate | sed 's/ [0-9]*$/ N/' | tr '\n' ,)" \
        "@@linkrate 00:00:5E:00:53:10 N,00:00:5E:00:53:52 1000 N,00:00:5E:00:53:51 100 N,"
    rm -f "$T/root/tmp/soapclient/link_rate/"*

    echo "192.168.50.0/24 dev br0" >"$T/data/routes"
    run poll
    is "no default route" "$(part internet | tr '\n' ,)" "@@internet,0,"
}

test_poll_without_sources() {
    normal_router
    rm -rf "$T/saved" && mkdir "$T/saved"
    mv "$T/root/proc" "$T/root/tmp" "$T/root/sys" "$T/saved/"
    for tool in config ip free brctl; do mv "$T/bin/$tool" "$T/saved/"; done
    run poll
    is "exit code without sources" "$code" 0
    is "poll without sources" "$(out | grep . | tr '\n' ,)" "@@phoniquiti 1,@@sys,@@ports,@@heat,@@internet,@@topology,@@jacks,@@switches,@@leases,@@satlog,@@end,"
    for tool in config ip free brctl; do mv "$T/saved/$tool" "$T/bin/"; done
    mv "$T/saved/proc" "$T/saved/tmp" "$T/saved/sys" "$T/root/"

    normal_router
    for tool in iwconfig wlanconfig apstats ping; do mv "$T/bin/$tool" "$T/saved/"; done
    run poll
    is "end without radio tools" "$(tail -n 1 "$T/out")" "@@end"
    is "radio without tools" "$(part 'radio ath0' | tr '\n' ,)" "@@radio ath0,"
    for tool in iwconfig wlanconfig apstats ping; do mv "$T/saved/$tool" "$T/bin/"; done
}

switches() { part switches | sed 1d | tr '\n' ,; }

test_poll_switches() {
    normal_router
    run poll
    is "nothing switched off" "$(switches)" ""
    echo 1 >"$T/root/tmp/led_state"
    run poll
    is "lights switched on again" "$(switches)" "lights on,"
    for odd in "" "0 1"; do
        echo "$odd" >"$T/root/tmp/led_state"
        run poll
        is "lights with [$odd]" "$(switches)" ""
    done
    rm "$T/root/tmp/led_state"

    # Only the lowest bit counts, and what cannot be read counts as on.
    for flags in "0x1002 0x1003 0x0 0x9 1" "0x 0xg 0x10000000000000002 0x1002;reboot 0x1002"; do
        n=1
        for value in $flags; do
            echo "$value" >"$net/eth$n/flags"
            n=$((n + 1))
        done
        run poll
        case $flags in 0x1002*) wanted="port 2 off,port 4 off," ;; *) wanted="port 1 off," ;; esac
        is "flags [$flags]" "$(switches)/$(cat "$T/err")" "$wanted/"
    done
    echo Orbipro_other >"$T/root/tmp/orbi_project"
    run poll
    is "jacks of another model" "$(switches)" "port 5 off,"

    # A device counts as blocked only if both rules are there and asked first.
    normal_router
    some_off
    printf '%s \n' "-s 0:0:5e:0:53:a -j DROP" "-s 0:0:5e:0:53:b -j ACCEPT" "-d 0:0:5e:0:53:b -j DROP" \
        "-s 0:0:5e:0:53:c/ff:ff:ff:0:0:0 -j DROP" "-s Broadcast -j DROP" "-p IPv4 -s 0:0:5e:0:53:d -j DROP" >>"$T/data/eb/PHONIQUITI"
    run poll
    is "half a block" "$(switches)" "lights off,port 5 off,blocked 02:00:5e:00:53:81,"
    # Another version of the tool prints the zeros.
    echo "-d 00:00:5E:00:53:0A -j DROP " >>"$T/data/eb/PHONIQUITI"
    run poll
    is "two blocks" "$(switches)" "lights off,port 5 off,blocked 02:00:5e:00:53:81,blocked 00:00:5e:00:53:0a,"
    for chain in INPUT OUTPUT; do
        cp "$T/data/eb/$chain" "$T/data/eb/before"
        on_top "$chain" "-j GUEST "
        run poll
        is "asked too late in $chain" "$(switches)" "lights off,port 5 off,"
        cp "$T/data/eb/before" "$T/data/eb/$chain"
    done
    echo ACCEPT >"$T/data/eb/PHONIQUITI.policy"
    run poll
    is "a chain that lets the others past the guest rules" "$(switches)" "lights off,port 5 off,"
    : >"$T/data/eb-fails"
    run poll
    is "no answer from the filter" "$(switches)/$(cat "$T/err")" "lights off,port 5 off,blocked ?,/"
}

# ---------------------------------------------------------------------------
# Refusals
# ---------------------------------------------------------------------------

refused() {
    refusals=$((refusals + 1))
    run "$1"
    is "refusing [$1]" "$code/$(out)/$(cat "$T/err")/$(cat "$T/log")" "2//refused/"
}

phone=02:00:5e:00:53:31

test_refusals() {
    normal_router
    refusals=0
    sat=00:00:5E:00:53:10
    while IFS= read -r request; do refused "$request"; done <<E

POLL
Poll
poll poll
poll now
poll;reboot
poll; reboot
poll|reboot
poll & reboot
poll&&reboot
poll||reboot
poll \$(reboot)
poll \`reboot\`
\$(reboot)
\`reboot\`
poll > $T/pwned
poll #
pol?
*
reboot
reboot -f
reboot-router now
reboot-router;poll
Reboot-Router
reboot-satellite
reboot-satellite  $sat
reboot-satellite $sat -s ResetToDefault
reboot-satellite -s ResetToDefault
reboot-satellite $sat;reboot
reboot-satellite $sat|reboot
reboot-satellite $sat&reboot
reboot-satellite \$(reboot)
reboot-satellite \`touch $T/pwned\`
reboot-satellite 192.168.50.24
reboot-satellite 00:00:5E:00:53
reboot-satellite 00:00:5E:00:53:10:00
reboot-satellite 00:00:5E:00:53:1G
reboot-satellite 00-00-5E-00-53-10
reboot-satellite 0000:5E:00:53:100
reboot-satellite :::::::::::::::::
reboot-satellite 00:00:5E:00:53:1*
reboot-satellite ??:??:??:??:??:??
REBOOT-SATELLITE $sat
kick
kick *
kick $phone ath0
kick $phone;reboot
kick $phone\$(reboot)
kick$TAB$phone
KICK $phone
kick \$SSH_ORIGINAL_COMMAND
lights
lights  on
lights ON
Lights on
lights on off
lights on;reboot
lights blink
lights \$(reboot)
port-off
port-off 0
port-off 10
port-off -1
port-off 2x
port-off a
port-off ?
port-off [1-9]
port-off eth1
port-off  2
port-off 2 3
port-off 2;reboot
port-off \$(reboot)
Port-off 2
port-on
port-on 0
port-on 2 down
port-on 2&reboot
port 2 off
block
block *
block $phone $sat
block $phone -j ACCEPT
block $phone;reboot
block \$(reboot)
block 02:00:5e:00:53
block $phone/$phone
block ! $phone
block$TAB$phone
BLOCK $phone
unblock
unblock all
unblock -F
unblock $phone;reboot
unblock $phone $phone
channel
channel 2.4
channel 2.4 6
channel 2.4 11 7
channel 2.4 11 12
channel 2.4 11 16
channel 2.4 11 1 6
channel 2.4 11 [16]
channel 2.4 011 6
channel 2.4 11 *
channel 2.4 11 36
channel 2x4 11 6
channel 2.4  11 6
channel 2.4 11 6;reboot
channel 2.4 \$(reboot) 6
channel 5 48
channel 5 48 5
channel 5 48 5200
channel 5 48 -36
channel 5 48 36 80
channel 5 48 36;reboot
channel 5 ath0 36
channel 6 48 36
channel wifi2 157 149
Channel 5 48 36
ebtables -F
config get satellite1
soapclient -a 192.168.50.24 -p 80 -m $sat -s ResetToDefault
sh
/bin/sh -c reboot
cat /etc/passwd
scp -t /tmp
E
    for request in " poll" "poll " "reboot-satellite " "reboot-satellite $sat " "reboot-satellite $sat$TAB" \
        "poll${NL}reboot" "${NL}poll" "poll$NL" "lights on$NL" "lights off " "port-off 2$NL" "port-off 2${NL}3" "port-on 2 " \
        "block $phone " "block $phone$NL" "block $phone${NL}reboot" "block ${NL}$phone" "unblock $phone$NL" " unblock $phone" \
        "channel 2.4 11 6 " "channel 2.4 11 6$NL" "channel 5 48 52${NL}reboot" "channel 5${TAB}48 52" "channel 5 48 $NL 52" \
        "reboot-satellite $sat${NL}-s ResetToDefault" "reboot-satellite $sat$NL" "kick $phone${NL}reboot" "kick ${NL}$phone" "poll$(printf '\r')" "-c reboot"; do
        refused "$request"
    done
    : >"$T/log"
    (
        unset SSH_ORIGINAL_COMMAND
        $shell "$T/gate" poll >"$T/out" 2>"$T/err"
        echo "$?" >"$T/code"
    )
    is "refusing no request" "$(cat "$T/code")/$(out)/$(cat "$T/err")/$(cat "$T/log")" "2//refused/"
    [ ! -e "$T/pwned" ] || bad "a refused request wrote a file"
    [ "$refusals" -ge 25 ] || bad "only $refusals refusals were tried"
}

# Well-formed, but not for a device the router allows it for.
declined() {
    run "$1"
    is "declining [$1]" "$code/$(out | cut -c1-7)/$(cat "$T/err")/$(calls 'soapclient|iwpriv|reboot')" "1/error: //"
}

test_declined() {
    normal_router
    echo "00:00:5E:00:53:90 192.168.50.25;reboot SXS80 -52" >"$T/data/satellite2"
    declined "reboot-satellite 00:00:5e:00:53:11"
    declined "reboot-satellite ff:ff:ff:ff:ff:ff"
    declined "reboot-satellite 02:00:5e:00:53:31"
    # Its radio's address, not its own.
    declined "reboot-satellite 06:00:5e:00:53:13"
    declined "reboot-satellite 00:00:5e:00:53:90"
    for ip in 192.168.50.999 192.168.50 192.168.50.24.1 0192.168.50.24 -a none; do
        echo "00:00:5E:00:53:90 $ip SXS80 -52" >"$T/data/satellite2"
        declined "reboot-satellite 00:00:5e:00:53:90"
    done
    # The satellite, on the backhaul.
    declined "kick 06:00:5e:00:53:13"
    declined "kick 06:00:5E:00:53:13"
    declined "kick 00:00:5e:00:53:10"
    declined "kick 00:00:5e:00:53:99"
    # A radio the topology names twice is not safe either.
    echo "NORMAL:AP:wifi2:ath2:x" >>"$T/root/tmp/wifi_topology"
    declined "kick 06:00:5e:00:53:13"
    rm "$T/root/tmp/wifi_topology"
    declined "kick 02:00:5e:00:53:31"
}

# Like `declined`, and says why.
because() {
    run "$1"
    is "declining [$1]" "$code/$(out)/$(cat "$T/err")/$(calls "$CHANGES")" "1/error: $2//"
}

# Phoniquiti's own computer is on jack 5, which the bridge calls 4.
at_home() {
    normal_router
    connection="192.168.50.30 50022 192.168.50.1 22"
    mkdir -p "$T/root/proc/net"
    {
        echo "IP address       HW type     Flags       HW address            Mask     Device"
        echo "192.168.50.7     0x1         0x2         00:00:5e:00:53:42     *        br-lan"
        echo "192.168.50.31    0x1         0x0         00:00:00:00:00:00     *        br-lan"
        echo "192.168.50.30    0x1         0x2         00:00:5E:00:53:C1     *        br-lan"
        echo "192.168.50.32    0x1         0x2         00:00:5e:00:53:c2     *        brwan"
        echo "192.168.50.33    0x1         0x2         00:00:5e:00:53:c3     *        br-lan"
    } >"$T/root/proc/net/arp"
    seen 4 00:00:5e:00:53:c1
}
# seen <the bridge's number> <address> [is it the router's own]
seen() { printf '  %s\t%s\t%s\t\t   0.01\n' "$1" "$2" "${3:-no}" >>"$T/data/macs"; }

test_lights() {
    normal_router
    run "lights off"
    is "lights off" "$code/$(out)/$(cat "$T/err")/$(cat "$T/root/tmp/led_state")" "0/ok//0"
    is "how the lights go off" "$(cat "$T/log")" "ledcontrol <-n> <power> <-c> <save> <-s> <off>
ledcontrol <-n> <all> <-c> <save> <-s> <off>"
    # What was saved must stay, or there are no colours left to come back.
    run "lights off"
    is "lights off again" "$code/$(out)/$(cat "$T/root/tmp/led_state")" "0/ok/0"
    is "nothing is saved twice" "$(cat "$T/log")" "ledcontrol <-n> <power> <-s> <off>
ledcontrol <-n> <all> <-s> <off>"
    run "lights on"
    is "lights on" "$code/$(out)/$(cat "$T/err")/$(cat "$T/root/tmp/led_state")" "0/ok//1"
    is "how the lights come back" "$(cat "$T/log")" "ledcontrol <-n> <power> <-c> <recover> <-s> <on>
ledcontrol <-n> <all> <-c> <recover> <-s> <on>"
    run "lights on"
    is "lights on again" "$code/$(out)/$(cat "$T/log")" "0/ok/"
    rm "$T/root/tmp/led_state"
    run "lights on"
    is "lights that were never off" "$code/$(out)/$(cat "$T/log")" "0/ok/"
    mv "$T/bin/ledcontrol" "$T/away"
    because "lights off" "this router has no way to switch its lights"
    [ ! -e "$T/root/tmp/led_state" ] || bad "the router notes lights it cannot switch"
    mv "$T/away" "$T/bin/ledcontrol"
}

lost="the router cannot tell where Phoniquiti itself is connected"

test_ports() {
    at_home
    for request in "port-off 3 eth2 down 0x1002" "port-off 3 eth2 down 0x1002" "port-on 3 eth2 up 0x1003" "port-on 3 eth2 up 0x1003" \
        "port-off 2 eth1 down 0x1002"; do
        set -- $request
        run "$1 $2"
        is "$1 $2" "$code/$(out)/$(cat "$T/err")/$(cat "$net/$3/flags")" "0/ok//$5"
        is "calls for $1 $2" "$(calls "$CHANGES")" "ip <link> <set> <$3> <$4>"
    done
    run poll
    is "the poll shows the port" "$(switches)" "port 2 off,"

    internet="this port is the one to the internet"
    because "port-off 1" "$internet"
    because "port-on 1" "$internet"
    for n in 6 7 8 9; do because "port-off $n" "the router has no such port"; done
    because "port-on 9" "the router has no such port"
    because "port-off 5" "Phoniquiti itself is connected through this port"
    # The other way round nothing can be lost.
    run "port-on 5"
    is "port-on 5" "$code/$(out)" "0/ok"

    # A satellite on a cable, behind a switch together with others.
    for m in 00:00:5E:00:53:12 06:00:5e:00:53:13; do
        at_home
        seen 3 00:00:5e:00:53:d1
        seen 3 "$m"
        because "port-off 4" "a satellite is connected through this port"
    done

    at_home
    : >"$T/data/ip-fails"
    run "port-off 3"
    is "a port that stays on" "$code/$(out)" "1/error: the router did not switch this port"
    at_home
    rm "$net/eth2/flags"
    mv "$T/bin/ip" "$T/away"
    run "port-off 3"
    is "no sign that it is off" "$code/$(out)" "1/error: the router did not switch this port"
    mv "$T/away" "$T/bin/ip"
    for at in "" 3 0x 0x1234 "0x3 x" "0x3;reboot"; do
        at_home
        echo "$at" >"$net/eth3/brport/port_no"
        because "port-off 4" "this port is not part of the home network"
    done

    # Another model: Linux's own numbers.
    at_home
    echo Orbipro_other >"$T/root/tmp/orbi_project"
    because "port-off 5" "$internet"
    because "port-off 4" "Phoniquiti itself is connected through this port"
    run "port-off 1"
    is "port-off of another model" "$code/$(out)/$(calls "$CHANGES")" "0/ok/ip <link> <set> <eth1> <down>"
    mv "$net/brwan" "$T/away"
    because "port-off 2" "the router does not say which port is the one to the internet"
    run "port-on 1"
    is "port-on all the same" "$code/$(out)" "0/ok"
    echo Orbipro6 >"$T/root/tmp/orbi_project"
    because "port-off 1" "$internet"
    mv "$T/away" "$net/brwan"
    connection=
}

# Whoever asks has to be found before anything is cut off.
test_caller() {
    at_home
    for connection in "" "-h 1 2 3" "192.168.50 1 2 3" "192.168.50.300 1 2 3" "192.168.50.99 1 2 3" "192.168.50.31 1 2 3" \
        "192.168.50.32 1 2 3" "fe80::5 1 2 3" '$(reboot) 1' "* 1 2 3"; do
        because "port-off 3" "$lost"
        because "block $phone" "$lost"
    done
    # Known, but the bridge has not seen it.
    connection="192.168.50.33 1 2 3"
    because "port-off 3" "$lost"
    connection=
    client="192.168.50.33 1 2"
    because "port-off 3" "$lost"
    client="192.168.50.30 50022 22"
    run "port-off 3"
    is "found by the other name" "$code/$(out)" "0/ok"
    client=
    connection="::ffff:192.168.50.30 50022 ::ffff:192.168.50.1 22"
    run "port-off 2"
    is "found by the long address" "$code/$(out)" "0/ok"
    at_home
    rm "$T/root/proc/net/arp"
    because "port-off 3" "$lost"
    at_home
    mv "$T/bin/brctl" "$T/away"
    because "port-off 3" "$lost"
    mv "$T/away" "$T/bin/brctl"
    # An entry of the router's own is not the caller.
    at_home
    sed -i '$d' "$T/data/macs"
    seen 4 00:00:5e:00:53:c1 yes
    because "port-off 3" "$lost"
    # Behind a satellite, so behind none of the jacks.
    at_home
    sed -i '$d' "$T/data/macs"
    seen 8 00:00:5e:00:53:c1
    run "port-off 5"
    is "asking from a satellite" "$code/$(out)" "0/ok"
    connection=
}

rules() { tr '\n' , <"$T/data/eb/$1"; }
rule_changes() { grep 'ebtables <-[^L]' "$T/log"; }
turned_away() { grep -E 'iwpriv <[a-z0-9]*> <[^g]' "$T/log" | tr '\n' ,; }

test_block() {
    at_home
    ecm=$T/root/sys/kernel/debug/ecm/ecm_db
    mkdir -p "$ecm"
    echo 0 >"$ecm/defunct_all"
    theirs=$(rules FORWARD)
    run "block 02:00:5E:00:53:31"
    is "block" "$code/$(out)/$(cat "$T/err")" "0/ok/"
    # The chain has to let everybody else go on before anything is sent there.
    is "how a block is made" "$(rule_changes)" "ebtables <-N> <PHONIQUITI> <-P> <RETURN>
ebtables <-A> <PHONIQUITI> <-s> <$phone> <-j> <DROP>
ebtables <-A> <PHONIQUITI> <-d> <$phone> <-j> <DROP>
ebtables <-D> <INPUT> <-j> <PHONIQUITI>
ebtables <-I> <INPUT> <-j> <PHONIQUITI>
ebtables <-D> <FORWARD> <-j> <PHONIQUITI>
ebtables <-I> <FORWARD> <-j> <PHONIQUITI>
ebtables <-D> <OUTPUT> <-j> <PHONIQUITI>
ebtables <-I> <OUTPUT> <-j> <PHONIQUITI>"
    is "NETGEAR's rules stay, below" "$(rules INPUT)/$(rules FORWARD)/$(rules OUTPUT)" \
        "-j PHONIQUITI ,$theirs/-j PHONIQUITI ,$theirs/-j PHONIQUITI ,"
    is "both radios for devices turn it away" "$(turned_away)" \
        "iwpriv <ath1> <addmac> <$phone>,iwpriv <ath1> <kickmac> <$phone>,iwpriv <ath0> <addmac> <$phone>,iwpriv <ath0> <kickmac> <$phone>,"
    is "the short cuts end" "$(cat "$ecm/defunct_all")" 1
    is "nothing else is touched" "$(calls 'soapclient|reboot|ledcontrol|ip <link>|iwpriv <ath[0-9]*> <maccmd>')" ""
    run poll
    is "the poll shows the block" "$(switches)" "blocked $phone,"

    # Again: no second rule, but the radios are told again.
    kept=$(rules PHONIQUITI)
    run "block $phone"
    is "block again" "$code/$(out)/$(rule_changes)/$(rules PHONIQUITI)" "0/ok//$kept"
    is "the radios again" "$(turned_away | tr , '\n' | grep -c addmac)" 2
    run "block 00:00:5e:00:53:41"
    is "a second device" "$code/$(out)/$(rule_changes)" "0/ok/ebtables <-A> <PHONIQUITI> <-s> <00:00:5e:00:53:41> <-j> <DROP>
ebtables <-A> <PHONIQUITI> <-d> <00:00:5e:00:53:41> <-j> <DROP>"

    # NETGEAR put a rule on top, then emptied a chain, and one of ours got lost.
    on_top FORWARD "-j GUEST "
    run "block $phone"
    is "back to the top" "$code/$(out)/$(rule_changes | tr '\n' ,)" \
        "0/ok/ebtables <-D> <FORWARD> <-j> <PHONIQUITI>,ebtables <-D> <FORWARD> <-j> <PHONIQUITI>,ebtables <-I> <FORWARD> <-j> <PHONIQUITI>,"
    is "only once" "$(grep -c PHONIQUITI "$T/data/eb/FORWARD")/$(sed -n 1p "$T/data/eb/FORWARD")" "1/-j PHONIQUITI "
    : >"$T/data/eb/INPUT"
    sed -i '/-s 2:0:5e:0:53:31/d' "$T/data/eb/PHONIQUITI"
    run "block $phone"
    is "mended" "$code/$(out)/$(rule_changes | tr '\n' ,)" \
        "0/ok/ebtables <-A> <PHONIQUITI> <-s> <$phone> <-j> <DROP>,ebtables <-D> <INPUT> <-j> <PHONIQUITI>,ebtables <-I> <INPUT> <-j> <PHONIQUITI>,"
    run poll
    is "both blocked" "$(switches | tr , '\n' | grep -c blocked)" 2

    # Letting one back leaves the other.
    run "unblock $phone"
    is "unblock" "$code/$(out)/$(cat "$T/err")" "0/ok/"
    is "the radios let it back" "$(turned_away)" "iwpriv <ath1> <delmac> <$phone>,iwpriv <ath0> <delmac> <$phone>,"
    run poll
    is "one is left" "$(switches)" "blocked 00:00:5e:00:53:41,"
    run "unblock $phone"
    is "unblock again" "$code/$(out)" "0/ok"
    run "unblock 00:00:5E:00:53:41"
    is "the last one" "$code/$(out)/$(rules PHONIQUITI)" "0/ok/"
    normal_router
    connection=
    run "unblock $phone"
    is "unblock on a fresh router, whoever asks" "$code/$(out)/$(cat "$T/err")/$(rules FORWARD)" "0/ok//$theirs"
}

test_block_oddities() {
    # A chain that would let everybody past NETGEAR's guest rules.
    at_home
    echo ACCEPT >"$T/data/eb/PHONIQUITI.policy"
    : >"$T/data/eb/PHONIQUITI"
    run "block $phone"
    is "the chain is set right" "$code/$(out)/$(cat "$T/data/eb/PHONIQUITI.policy")" "0/ok/RETURN"

    # A radio with another kind of list, or none, or one for satellites too.
    at_home
    echo 1 >"$T/data/maccmd.ath0"
    run "block $phone"
    is "a list of whom to let in stays as it is" "$code/$(out)/$(turned_away)" "0/ok/iwpriv <ath1> <addmac> <$phone>,iwpriv <ath1> <kickmac> <$phone>,"
    run "unblock $phone"
    is "and on the way back" "$code/$(out)/$(turned_away)" "0/ok/iwpriv <ath1> <delmac> <$phone>,"
    for kind in 0 3 22 ""; do
        echo "$kind" >"$T/data/maccmd.ath0"
        echo "$kind" >"$T/data/maccmd.ath1"
        run "block $phone"
        is "kind of list [$kind]" "$code/$(out)/$(turned_away)" "0/ok/"
    done
    at_home
    echo "BACKHAUL:AP:wifi1:ath1:x" >>"$T/root/tmp/wifi_topology"
    run "block $phone"
    is "never on a satellite's radio" "$code/$(out)/$(turned_away)" "0/ok/iwpriv <ath0> <addmac> <$phone>,iwpriv <ath0> <kickmac> <$phone>,"
    at_home
    rm "$T/root/tmp/wifi_topology"
    run "block $phone"
    is "no radios known" "$code/$(out)/$(turned_away)" "0/ok/"

    # Whom it never keeps out.
    at_home
    echo "00:00:5e:00:53:90 none SXS80" >"$T/data/satellite2"
    # Everybody, nobody, and groups, which have an odd first byte.
    for b in ff FF 00; do because "block $b:$b:$b:$b:$b:$b" "this is not the address of one device"; done
    for b in 01 33 03 0F eb Fd; do because "block $b:00:5e:00:53:31" "this is not the address of one device"; done
    echo 02:00:5e:00:53:71 >"$net/eth3/address"
    for m in 00:00:5e:00:53:01 02:00:5E:00:53:01 06:00:5e:00:53:03 02:00:5e:00:53:71; do because "block $m" "this is the router itself"; done
    for m in 00:00:5e:00:53:90 06:00:5e:00:53:93 02:00:5E:00:53:9F; do because "block $m" "this is a satellite"; done
    for m in 00:00:5e:00:53:c1 00:00:5E:00:53:C1; do because "block $m" "Phoniquiti itself runs on this device"; done

    # A filter that is not there, or does not keep what it was told.
    : >"$T/data/eb-fails"
    run "block $phone"
    is "no filter" "$code/$(out)/$(calls "$CHANGES")" "1/error: the router's filter does not answer/"
    run "unblock $phone"
    is "no filter to undo in" "$code/$(out)/$(turned_away)" \
        "1/error: the router's filter does not answer/iwpriv <ath1> <delmac> <$phone>,iwpriv <ath0> <delmac> <$phone>,"
    rm "$T/data/eb-fails"
    : >"$T/data/eb-forgets"
    run "block $phone"
    is "a filter that forgets" "$code/$(out)/$(turned_away)/$(rules PHONIQUITI)" "1/error: the router did not take the block//"
    connection=
}

moves() { grep doth "$T/log" | tr '\n' ,; }
offers() { part channels | tr '\n' ,; }

test_channel() {
    normal_router
    for request in "2.4 11 6 ath1 2.437" "2.4 6 1 ath1 2.412" "2.4 1 11 ath1 2.462" "5 48 52 ath0 5.26" "5 52 36 ath0 5.18"; do
        set -- $request
        run "channel $1 $2 $3"
        is "channel $1 $2 $3" "$code/$(out)/$(cat "$T/err")/$(cat "$T/data/radio.$4")" "0/ok//$5"
        is "calls for channel $1 $2 $3" "$(grep -E "^($CHANGES)" "$T/log")" "iwpriv <$4> <doth_chanswitch> <$3> <10>"
    done
    normal_router
    because "channel 2.4 6 1" "the router is not on this channel any more"
    because "channel 2.4 1 11" "the router is not on this channel any more"
    because "channel 5 36 52" "the router is not on this channel any more"
    # The link to the satellites is on channel 157.
    because "channel 5 157 149" "the router is not on this channel any more"
    for to in 157 149 100 37 048 00; do because "channel 5 48 $to" "this radio does not offer this channel"; done
    offer ath1 "1 2 3 4 5 6 7 8 9 10"
    run "channel 2.4 11 6"
    is "what is offered" "$code/$(out)" "0/ok"
    normal_router
    offer ath1 "6 11"
    because "channel 2.4 11 1" "this radio does not offer this channel"
    : >"$T/data/offer.ath1"
    because "channel 2.4 11 6" "this radio does not offer this channel"

    # A satellite that lost its own link can be on 2.4 GHz.
    normal_router
    cp "$T/data/sta.ath11" "$T/data/before"
    cp "$T/data/sta.ath2" "$T/data/sta.ath11"
    because "channel 2.4 11 6" "a satellite is connected through this radio right now"
    run "channel 5 48 52"
    is "the other radio" "$code/$(out)/$(moves)" "0/ok/iwpriv <ath0> <doth_chanswitch> <52> <10>,"
    cp "$T/data/before" "$T/data/sta.ath11"

    # On 5 GHz, a chip with satellites on it is theirs, whatever else it does.
    normal_router
    echo "BACKHAUL:AP:wifi0:ath01:x" >>"$T/root/tmp/wifi_topology"
    because "channel 5 48 52" "the router has no such radio"
    run poll
    is "nor is it offered" "$(offers)" "@@channels wifi1,$(section 'channels wifi1'),"
    normal_router
    echo "NORMAL:AP:wifi2:ath21:x" >>"$T/root/tmp/wifi_topology"
    cp "$T/data/radio.ath2" "$T/data/radio.ath21"
    cp "$T/data/offer.ath2" "$T/data/offer.ath21"
    because "channel 5 157 149" "the router is not on this channel any more"
    run poll
    is "the satellites' chip is not offered" "$(offers | grep -c wifi2)" 0
    rm "$T/data/radio.ath21" "$T/data/offer.ath21"

    # What can go wrong.
    normal_router
    : >"$T/data/csa-fails"
    run "channel 5 48 52"
    is "the radio refuses" "$code/$(out)/$(cat "$T/err")" "1/error: the router did not take the new channel/"
    rm "$T/data/csa-fails"
    : >"$T/data/csa-hangs"
    run "channel 5 48 52"
    is "no sign of the new channel" "$code/$(out)/$(cat "$T/err")/$(moves)" "0/waiting//iwpriv <ath0> <doth_chanswitch> <52> <10>,"
    rm "$T/data/csa-hangs" "$T/root/tmp/wifi_topology"
    because "channel 5 48 52" "the router has no such radio"
    normal_router
    : >"$T/data/radio.ath0"
    because "channel 5 48 52" "the router has no such radio"
    normal_router
}

# ---------------------------------------------------------------------------
# Actions
# ---------------------------------------------------------------------------

test_actions() {
    normal_router
    echo "00:00:5e:00:53:90 192.168.50.25 SXS80 5SECRET00001A -52 V4.3.3.200 0 None 5GHz 2" >"$T/data/satellite2"
    for request in "00:00:5E:00:53:10 192.168.50.24 00:00:5E:00:53:10" "00:00:5e:00:53:10 192.168.50.24 00:00:5E:00:53:10" \
        "00:00:5E:00:53:90 192.168.50.25 00:00:5e:00:53:90"; do
        set -- $request
        run "reboot-satellite $1"
        is "reboot-satellite $1" "$code/$(out)/$(cat "$T/err")" "0/ok/"
        is "soapclient for $1" "$(calls 'soapclient|iwpriv|reboot')" "soapclient <-a> <$2> <-p> <80> <-m> <$3> <-s> <Reboot>"
    done
    : >"$T/data/soap-fails"
    run "reboot-satellite 00:00:5e:00:53:10"
    is "soapclient fails" "$code/$(out | cut -c1-7)" "1/error: "

    for request in "02:00:5e:00:53:31 ath0" "02:00:5E:00:53:31 ath0" "00:00:5e:00:53:41 ath1"; do
        set -- $request
        run "kick $1"
        is "kick $1" "$code/$(out)/$(cat "$T/err")" "0/ok/"
        is "iwpriv for $1" "$(calls 'soapclient|iwpriv|reboot')" "iwpriv <$2> <kickmac> <$(echo "$1" | tr A-F a-f)>"
    done

    run reboot-router
    is "reboot-router" "$code/$(out)/$(cat "$T/err")" "0/ok/"
    is "the answer comes before the restart" "$(calls reboot)" ""
    tries=0
    while [ -z "$(calls reboot)" ] && [ "$tries" -lt 10 ]; do
        sleep 1
        tries=$((tries + 1))
    done
    is "the restart" "$(calls 'soapclient|iwpriv|reboot')" "reboot"
}

for shell in sh dash "busybox sh"; do
    command -v "${shell%% *}" >/dev/null 2>&1 || continue
    before=$passed
    test_poll
    test_poll_oddities
    test_poll_without_sources
    test_poll_switches
    test_refusals
    test_declined
    test_lights
    test_ports
    test_caller
    test_block
    test_block_oddities
    test_channel
    test_actions
    echo "$shell: $((passed - before)) checks passed, $refusals requests refused"
done
if [ "$failed" -gt 0 ]; then
    echo "$failed checks failed"
    exit 1
fi
echo "all passed"
