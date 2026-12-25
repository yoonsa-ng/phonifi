# The router's side

Phoniquiti's key can run one script on the router, `router/phoniquiti-gate`.
It accepts exactly these commands and refuses everything else:

| Command | Effect |
|---|---|
| `poll` | Prints the text described below. Reads only. |
| `reboot-satellite <mac>` | Asks one satellite, which the router must already list, to restart |
| `reboot-router` | Restarts the router |
| `kick <mac>` | Disconnects a Wi-Fi device that is on the router's own radios |
| `lights off`, `lights on` | Switches the router's own lights |
| `port-off <1-9>`, `port-on <1-9>` | Switches one jack, by its number on the case. Never the one to the internet |
| `block <mac>`, `unblock <mac>` | Lets nothing through for one device any more, or again |
| `channel <2.4 or 5> <from> <to>` | Moves the radio for devices on one band, if it is on `from` and offers `to`. On 2.4 GHz only to 1, 6 or 11. Never the link to the satellites |

A restart of the router ends whatever was switched off or blocked, and it
chooses its channels again. `port-off`
also refuses a jack that a satellite or Phoniquiti itself is behind, and
`block` refuses the router, a satellite and Phoniquiti's own computer. If the
router cannot tell where the caller is connected, it refuses both.

`block` puts two rules for the device into a chain of its own, `PHONIQUITI`,
which `ebtables` asks first for everything that enters, crosses or leaves the
router's bridge. The router's own radios for devices turn it away as well, but
only if their list already says whom to keep out. NETGEAR's access control
stays as it is.

`channel` announces the move to the devices first (`iwpriv athN
doth_chanswitch`), so that they can follow. It refuses while a satellite is
connected through the same radio. It answers `waiting` if the radio has not
arrived after 8 seconds, as on a channel with radar, where it listens for a
minute first.

All but `poll` answer `ok`, or `error: ` and the reason.

The key's line in `authorized_keys`:

```
command="/bin/sh /usr/sbin/phoniquiti-gate",restrict ssh-ed25519 AAAA... phoniquiti
```

The script reads the request from `SSH_ORIGINAL_COMMAND`. It must work with
BusyBox 1.24 `ash` and BusyBox tools.

## What must never be printed

- Wi-Fi names, the neighbours' too, passwords or keys. `iwconfig` prints a key: take the frequency
  from it and nothing else.
- The public IP address, serial numbers, or the router's settings.

## Poll text

Sections start with a line `@@name`, sometimes with arguments. A section whose
source is missing is printed with an empty body or left out. Unknown sections
are ignored, so the script can grow. Lines may end in spaces. Bytes that are
not UTF-8 can appear.

| Section | Body | Source on the router |
|---|---|---|
| `@@phoniquiti 1` | empty; the format's version | |
| `@@sys` | four lines: `/proc/uptime`, `/proc/loadavg`, the `cpu` line of `/proc/stat`, the `Mem:` line of `free` | |
| `@@ports` | per jack: number, `wan` or `lan`, Mbit/s (`0`: nothing plugged in), bytes received, bytes sent | `/sys/class/net/eth*` |
| `@@jacks` | `MAC number`: which wired device is behind which jack | `brctl showmacs br-lan` |
| `@@switches` | what is switched off: `lights on` or `lights off`, `port N off`, `blocked <mac>`; `blocked ?` if the filter does not answer. Without a line for the lights nobody has used them since the router started, and they are on | `/tmp/led_state`, the flags in `/sys/class/net`, `ebtables -L` |
| `@@heat` | the hottest place on the chip, in °C | `/sys/class/thermal` |
| `@@air wifiN` | how busy the channel is, in % of the time: with the router's own traffic, with everybody else's; then the number of other networks heard | `apstats -r`, `wlanconfig athN list ap` |
| `@@channels wifiN` | the channels that `channel` can move this radio to; missing for one that it cannot move | `wlanconfig athN list chan` |
| `@@internet` | `1` or `0`: is there a default route | `ip route` |
| `@@topology` | `ROLE:AP:wifiN:athN:...`, ROLE is `NORMAL` or `BACKHAUL`; only the first four fields are printed | `/tmp/wifi_topology` |
| `@@radio athN` | the frequency, such as `5.785`; empty if unknown | `iwconfig athN` |
| `@@sta athN` | station rows and their `SNR` lines | `wlanconfig athN list sta` |
| `@@ap <mac>` | `name = value` lines for one station | `apstats -s -m <mac>` |
| `@@satellite <n>` | one line per satellite, without the serial number | `config get satellite<n>`, until one is empty |
| `@@satping <mac>` | the reply line of one ping, or empty | `ping -c1 -W1` |
| `@@satdevices <mtime>` | JSON | `/tmp/netscan/satellite_attached_dev` |
| `@@linkrate <satellite mac> <mtime>` | `MAC rate rate` lines | `/tmp/soapclient/link_rate/*` |
| `@@devices <mtime>` | JSON, only the fields listed below | `/tmp/netscan/attach_online_device` |
| `@@leases` | `MAC;IP;NAME` | `/tmp/udhcpd_clients`, first three fields |
| `@@satlog` | the newest 20 lines where a satellite disconnects or reconnects | `/tmp/log/soapclient/soap_agent` |
| `@@end` | empty; proves the poll is complete | |

Names of radios are discovered on every poll. The router adds and removes
radios by itself, for example while a satellite is gone. VLAN interfaces
(`ath0.20`) are not radios.

### Reading the sections

**`@@sta`** rows have fixed columns, but some are empty, so splitting on spaces
only works from the left up to `RXSEQ` and from the right for `RXNSS TXNSS
PSMODE`. The left columns are: address, AID, channel, TX rate, RX rate, RSSI,
min RSSI, max RSSI, idle seconds, TXSEQ, RXSEQ. Rates look like `1921M`. The
connected time is the only `HH:MM:SS` token and hours can exceed 99. The mode
is the only token starting `IEEE80211_MODE_`; its trailing number is the
channel width. The order of the last three numbers is RX streams, TX streams,
power save. The `SNR` line belongs to the row above it. The header can repeat
in the middle of the list.

**`@@ap`** gives the traffic counters: `Tx Success Data Bytes` is router to
device, `Rx Data Bytes` is device to router. Rates are in `Average Tx Rate
(kbps)` and `Average Rx Rate (kbps)`; prefer them to the columns. On a healthy
link the transmit rate still reads 48000 about one time in three, because the
router reports the last control frame. The highest reading of the last 60
seconds is right.

**`@@ports`** counts bytes since the start of the router. Speeds come from two
polls and the uptime in `@@sys`, which has fractions of a second. On this router
the jack marked 1, the internet's, is `eth5`, and `eth1` to `eth4` are 2 to 5.

**`@@satellite`** fields: MAC, IP, model, signal in dBm, firmware, a number,
the MAC of the unit it hangs off (or `None`), band, status. Status `0` is
disconnected, and the signal is then `-100`. Anything else is connected.

**`@@satdevices`** is a list of objects, each with one satellite's MAC as the
key and a list of devices as the value. `attached rssi` is a 0-100 score, and
100 for wired devices. The IP address and name can be empty.
`attached connection type` is `wired`, `2.4G Wireless1`, `5G Wireless1` and
similar.

**`@@linkrate`** gives Mbit/s, satellite to device first.

**`@@devices`** fields kept: `DeviceMAC`, `DeviceIP`, `DeviceName`,
`DeviceTypeName`, `DeviceModel`, `ConnectionInterface`, `ConnAPMac`. The name
`Unknown` or an empty one means none. The type and the model are the router's
guesses, and Phoniquiti does not use them. The router refreshes this about every 15
minutes, so a device can be on a radio's list and not here, or the reverse.

**`@@satlog`** lines, in UTC. Others are ignored:

```
{2026-01-15 03:45:46}[agent.c:416] satellite 00:00:5E:00:53:10 disconnect
{2026-01-15 04:02:23}[agent.c:544] satellite 00:00:5E:00:53:10 reconnect
```
