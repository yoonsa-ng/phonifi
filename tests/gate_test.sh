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
[ -f "$T/data/routes" ] && cat "$T/data/routes"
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
fake "$T/bin/iwpriv" </dev/null
fake "$T/bin/reboot" </dev/null
for tool in reboot soapclient iwpriv ping config wlanconfig awk tr; do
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

# The router's files, as the sample poll shows them plus what must stay there.
normal_router() {
    jacks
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
    SSH_ORIGINAL_COMMAND=$1 $shell "$T/gate" >"$T/out" 2>"$T/err" </dev/null
    code=$?
}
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

test_poll() {
    normal_router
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
    is "poll without sources" "$(out | grep . | tr '\n' ,)" "@@phoniquiti 1,@@sys,@@ports,@@heat,@@internet,@@topology,@@jacks,@@leases,@@satlog,@@end,"
    for tool in config ip free brctl; do mv "$T/saved/$tool" "$T/bin/"; done
    mv "$T/saved/proc" "$T/saved/tmp" "$T/saved/sys" "$T/root/"

    normal_router
    for tool in iwconfig wlanconfig apstats ping; do mv "$T/bin/$tool" "$T/saved/"; done
    run poll
    is "end without radio tools" "$(tail -n 1 "$T/out")" "@@end"
    is "radio without tools" "$(part 'radio ath0' | tr '\n' ,)" "@@radio ath0,"
    for tool in iwconfig wlanconfig apstats ping; do mv "$T/saved/$tool" "$T/bin/"; done
}

# ---------------------------------------------------------------------------
# Refusals
# ---------------------------------------------------------------------------

refused() {
    refusals=$((refusals + 1))
    run "$1"
    is "refusing [$1]" "$code/$(out)/$(cat "$T/err")/$(cat "$T/log")" "2//refused/"
}

test_refusals() {
    normal_router
    refusals=0
    sat=00:00:5E:00:53:10
    phone=02:00:5e:00:53:31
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
config get satellite1
soapclient -a 192.168.50.24 -p 80 -m $sat -s ResetToDefault
sh
/bin/sh -c reboot
cat /etc/passwd
scp -t /tmp
E
    for request in " poll" "poll " "reboot-satellite " "reboot-satellite $sat " "reboot-satellite $sat$TAB" \
        "poll${NL}reboot" "${NL}poll" "poll$NL" \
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
    test_refusals
    test_declined
    test_actions
    echo "$shell: $((passed - before)) checks passed, $refusals requests refused"
done
if [ "$failed" -gt 0 ]; then
    echo "$failed checks failed"
    exit 1
fi
echo "all passed"
