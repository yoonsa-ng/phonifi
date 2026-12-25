# API

JSON over HTTP. No login: the server only answers private addresses and the
ranges in `server.allow_ranges`. Times are Unix seconds, UTC. Missing data is
`null`, never a guess. The types are in `src/model.rs`; field comments there
are part of this description.

## Reading

### `GET /health`
`200 {"ok": true, "version": "0.0.0.2"}` as long as the server runs, whatever
the router does.

### `GET /api/state`
The whole current picture (`Snapshot`). `freshness.now`, `age_s` and `stale`
are worked out for each request. When `stale` is true the rest is the last
known data and must be shown greyed out, with `freshness.error`.

```json
{
  "version": "0.0.0.2",
  "demo": false,
  "freshness": {"now": 1768440000, "last_good_poll": 1768439995, "age_s": 5,
                "stale": false, "stale_after_s": 30, "error": null, "problems": []},
  "router": {"reachable": true, "internet": true, "uptime_s": 384692, "load1": 2.4,
             "cpu_pct": 11.9, "mem_pct": 47.7, "temperature_c": 64.0,
             "down_mbps": 19.4, "up_mbps": 2.1,
             "ports": [{"port": 1, "internet": true, "link_mbps": 2500, "to_mbps": 2.1, "from_mbps": 19.4}],
             "radios": [{"chip": "wifi1", "band": "2.4", "channel": 11, "for_devices": true,
                         "for_satellites": true, "own_pct": 5.0, "others_pct": 46.0,
                         "networks": 14, "client_count": 4,
                         "channels": [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]}],
             "lights": null, "ports_off": [4],
             "wanted_off": {"lights": false, "ports": [4]},
             "blocked": [{"mac": "02:00:5e:00:53:44", "name": "Old phone", "since": 1768430000,
                          "wanted": true, "in_place": true, "connected": false}]},
  "internet": {"answers": true, "ms": 10.4, "since": 1768430000, "fault": null},
  "satellites": [{
    "mac": "00:00:5e:00:53:10", "name": "Upstairs", "ip": "192.168.1.24",
    "model": "SXS80", "firmware": "V4.3.3.200", "state": "up", "since": 1768430000,
    "failing": [], "ping_ms": 1.7, "client_count": 5,
    "backhaul": {"tx_mbps": 1921, "rx_mbps": 1921, "ceiling_mbps": 2402, "rssi_dbm": -50,
                 "snr_db": 42, "channel": 157, "width_mhz": 80, "streams_tx": 4,
                 "streams_rx": 4, "connected_s": 6520}
  }],
  "clients": [{
    "mac": "00:00:5e:00:53:21", "name": "Living room TV", "name_source": "owner",
    "kind": "tv", "kind_source": "announced",
    "automatic": {"name": "EXAMPLE-55", "name_source": "router", "kind": "tv", "kind_source": "announced"},
    "hostname": "EXAMPLE-55", "announced_name": "Living room", "model": "Example TV 55",
    "maker": "Example", "ip": "192.168.1.60", "satellite": "00:00:5e:00:53:10",
    "link": "wifi", "band": "5", "port": null, "here": {"since": 1768433400, "witnessed": true}, "tx_mbps": 866, "rx_mbps": 866, "signal_dbm": null,
    "signal_score": 56, "connected_s": 6600, "tx_bytes": null, "rx_bytes": null,
    "to_mbps": null, "from_mbps": null, "owner": "Sam", "watched": false,
    "is_new": false, "blocked": false, "private_mac": false, "first_seen": 1768000000
  }],
  "missing": [{"mac": "00:00:5e:00:53:4c", "name": "NAS", "since": 1768439000}]
}
```

- `state`: `up`, `degraded`, `hung`, `down`, `unknown`.
- `failing`: any of `backhaul`, `ping`, `canary`.
- `name_source`: `owner` (typed on the page), `alias` (the file of names),
  `router`, `dhcp`, `announced` (the device's own answer), `mac`.
- `kind`: what the device is, or null if that is not clear. The words are in
  `Kind` in `src/model.rs`. `kind_source`: `owner` (picked on the page),
  `announced`, `name` or `maker`; the last two are guesses.
- `automatic`: the name and kind without the owner's.
- `owner`: whose it is, as typed on the page. Nobody guesses it. `watched`: it
  is worth a warning when it is gone. `missing` lists the watched devices that
  are not connected, except those that are blocked; it is empty while the data
  is stale.
- `to_mbps` and `from_mbps`: what flows right now. Known on the router's own
  Wi-Fi, and for a wired device that has one of the router's jacks to itself.
- `model` and `announced_name` are what the device answered when it was asked.
  The router's own guesses at models and types are not used.
- `port`: the jack a wired device is on, at its own unit. `tx_mbps` and
  `rx_mbps` of a wired device are that jack's speed; behind a switch, several
  devices share it.
- `connected_s` is what the router or the satellite reports, and they do that
  for Wi-Fi only. `here` is what PhoniFi saw by itself: connected `since`
  then, or, if `witnessed` is false, at least since then, because the device was
  there when the watching began.
- `router.internet` is the router's word: it has a route to somewhere.
  `internet` is PhoniFi's own check, or null if it is off or has not
  finished once. `fault`: `router` (it does not answer), `cable` (nothing on
  its internet jack), `provider` (everything up to there works).
- `ports`: `to_mbps` leaves the router through that jack. `link_mbps` is null
  if nothing is plugged in. `own_pct` and `others_pct` say for how much of the
  time the channel is taken, by the router's own traffic and by everybody
  else's, which can include that of a satellite.
- `router.hot`: it has been at 90 °C or more for a minute and has not been
  below 85 °C for a minute since.
- `temperature_c`, the speeds, `ports` and the numbers in `radios` need the
  router script of 0.0.0.6 or later. Before that they are null or empty.
- `channels` of a radio: where the router's script can move it. Null if it cannot:
  an older script than that of 0.0.0.13, or the link to the satellites.
- `lights`: false if they are switched off, true if somebody switched them on
  again, null if nobody has used them since the router started, so they are on.
- `ports_off`: the router's jacks that are switched off. Null if the script on
  the router is too old to switch anything, or before the first poll. `lights`
  is null then, too.
- `wanted_off`: what the owner switched off here. It can differ from the
  router's own word for a while: a restart of the router ends everything, and
  PhoniFi then does it again.
- `blocked`: everybody who is kept out or should be, connected or not.
  `in_place` is the router's word, null if it does not say. `wanted` is the
  owner's; if it is false, somebody else blocked the device, and `since` is
  null. `connected`: a satellite still lists it. A client's own `blocked` is
  true if the router keeps it out now.
- Clients are sorted by name. A satellite is not a client.

### `GET /api/history/backhaul?satellite=<mac>&hours=24`
`{"satellite": "...", "step_s": 60, "points": [BackhaulMinute, ...]}`, oldest
first. `hours` is 1 to 720. More than 1500 points are merged into equal steps
(`step_s` says how long): lowest `min`, highest `max`, `avg` weighted by
`samples`, worst state. Minutes without data are left out, not filled in.

### `GET /api/outages?days=30`
`days` is 1 to 3650. `{"outages": [Outage, ...]}`, newest first. `ended_at` is null while it lasts.

### `GET /api/events?limit=100`
`{"events": [Event, ...]}`, newest first. `limit` is 1 to 2000. `from` and `to`
narrow it to a time, `mac` to one device or satellite.

### `GET /api/alerts?days=30`
What the owner would want to have been told, newest first, each trouble once:
```json
{"days": 30, "alerts": [{"at": 1768400000, "kind": "internet_out", "level": "critical",
  "ended_at": 1768400360, "ongoing": false, "mac": null,
  "text": "The internet went out beyond the router: the modem or the provider", "more": null}]}
```

`days` is 1 to 365. `kind`: `satellite_out`, `internet_out` (a minute or
longer), `router_unreachable`, `router_restarted`, `router_hot`, `watched_gone`
(two minutes or longer), `channel_changed` or `new_device`. `level`: `critical`, `warning` or
`info`. If `ended_at` is null and `ongoing` false, it has no length, or nobody
saw its end. A restart, and the internet that is gone with it, belong to the
router's silence.

### `GET /api/devices?days=30`
`{"devices": [{"mac", "name", "kind", "owner", "watched", "first_seen", "last_seen"}, ...]}`:
everybody who was here in that time, connected now or not.

### `GET /api/devices/<mac>/history?hours=24`
```json
{"device": {"mac": "...", "name": "...", "kind": "phone", "owner": "Sam", "watched": false, "first_seen": 1768000000, "last_seen": 1768440000},
 "from": 1768353900, "to": 1768440300, "step_s": 300,
 "points": [{"ts": 1768440000, "online": 1.0, "satellite": null,
             "signal": {"min": -58, "avg": -55, "max": -52}, "tx_bytes": 8100000, "rx_bytes": 910000}]}
```

`hours` is 1 to 720. `online` is the part of the step it was there. Times
without a point are those when nobody watched. `signal` is in dBm at the router
and a score from 0 to 100 at a satellite. Traffic is known only on the router's
own Wi-Fi and, since 0.0.0.8, for a wired device that has one of the router's
jacks to itself. `404` for a device never seen.

### `GET /api/usage?hours=24`
`{"hours", "devices": [{"mac", "name", "kind", "owner", "tx_bytes", "rx_bytes"}]}`,
the busiest first. `tx_bytes` went to the device. `hours` is 1 to 720. What
moved on a satellite is not in it.

### `GET /api/usage/history?hours=24&utc_offset_min=60`
The same hour by hour, and what went through the internet jack:
```json
{"hours": 24, "from": 1768356000, "step_s": 3600, "count": 24,
 "internet": {"down_bytes": 9100000000, "up_bytes": 800000000, "steps": [[410000000, 32000000], null, ...]},
 "devices": [{"mac": "...", "name": "...", "kind": "tv", "owner": null,
              "tx_bytes": 5200000000, "rx_bytes": 210000000, "steps": [[380000000, 9000000], null, ...]}]}
```

A step is an hour for up to 24 hours, six hours for up to 7 days, and a day
beyond that; the last one is still going on. With `utc_offset_min`, the
minutes that the reader's clock is ahead of UTC (-840 to 840), days begin at
the reader's midnight. A step without data is null. The internet's bytes are
worked out from the average speed of each minute.

### `GET /api/moment?at=1768440000`
How it was in the five minutes that `at` lies in:
```json
{"from": 1768440000, "to": 1768440300, "watched": true, "devices_known": true,
 "router": {"reachable": true, "internet": null, "temperature_c": 64.0, "down_mbps": 19.4, "up_mbps": 2.1},
 "internet": {"answers": true, "fault": null, "ms": 10.4},
 "satellites": [{"mac": "...", "name": "Upstairs", "state": "up", "since": null,
                 "backhaul": {"tx_mbps": 1921, "rssi_dbm": -50}}],
 "clients": [{"mac": "...", "name": "...", "kind": "tv", "owner": null, "satellite": null,
              "link": "wifi", "band": "5", "port": null, "signal_dbm": -49, "signal_score": null,
              "to_mbps": 8.2, "from_mbps": 0.4}]}
```

The parts are made like those of `/api/state`, with less in them. `watched` is
false if nothing at all was saved then, `devices_known` if the devices were not. `internet` is null if it was not
checked, `backhaul` if there was no link. `state` is the worst of these
minutes, the rest are averages. `link`, `band` and `port` are null from before
0.0.0.8. Names, kinds and owners are today's.

### `GET /api/router?hours=24`
`{"from", "to", "step_s", "points": [{"ts", "down", "up", "temperature_c"}],
"air_step_s", "air": [{"chip", "points": [{"ts", "own", "others"}]}]}`. `hours`
is 1 to 720. `down` and `up` are the internet jack's Mbit/s, `own` and `others`
percent of the time, all as `min`, `avg` and `max`.

### `GET /api/internet?hours=24`
```json
{"enabled": true, "checks": ["1.1.1.1:443", "8.8.8.8:443"], "every_s": 10,
 "from": 1768353660, "to": 1768440060, "step_s": 60,
 "points": [{"ts": 1768440000, "tries": 6, "failed": 0, "ms": {"min": 9.1, "avg": 10.4, "max": 13.0}}],
 "outages": [{"id": 3, "started_at": 1768400000, "ended_at": 1768400360, "fault": "provider",
              "ms_before": 10.2, "ms_after": 11.0}],
 "summary": {"watched_s": 86400, "out_s": 360, "ms": 10.6}}
```

`hours` is 1 to 720. `ms_before` and `ms_after` are the average answers in the
five minutes on either side of the outage, or null if there were none.

### `GET /api/timeline?hours=24`
Who was where and what was out, as stretches of time: `internet` (`fault`; null
if it is not checked), `router` (when it did not answer), `satellites` (each with `spans` of a
`state`), `devices` (each with its `owner`, `spans` on a `satellite`, null for
the router, and `jacks`: the times on a `port` of the router or a `satellite`),
and `unwatched`: the times without data for the `internet`, the `router`, the
`devices` and the `jacks`. `hours` is 1 to 168; `to` moves the end into the past.

### `GET /api/speedtest?hours=24`
`hours` is 1 to 720.

```json
{"enabled": true, "running": false, "every_minutes": 60, "wired_limit_mbps": 940,
 "next_at": 1768443600, "tests": [SpeedTest, ...]}
```

`tests` is oldest first and includes skipped ones. `enabled` is false without
`[speedtest]` in the settings; then the rest is null, false or empty.
`next_at` is null if only the button starts a test.

### `GET /api/internet-speed?hours=24`
`hours` is 1 to 720.

```json
{"enabled": true, "running": false, "every_hours": 12, "seconds": 5,
 "wired_limit_mbps": 940, "next_at": 1768443600, "tests": [
  {"id": 7, "at": 1768400400, "down_mbps": 858.4, "up_mbps": 93.5, "ms": 5.7,
   "bytes": 595000000, "skipped": null, "requested": false}]}
```

`tests` is oldest first. One without a result has the reason in `skipped`, and
the numbers are null; the schedule then tries again within the hour. `bytes` is
what the test itself used, both ways. `seconds` is for each way. `enabled` is
false without `[internet_speed]` in the settings; then the rest is null, false
or empty. `next_at` is null if only the button starts a test.

### `GET /api/neighbours`
The last scan of the Wi-Fi networks around the computer PhoniFi runs on.

```json
{"enabled": true, "running": false, "every_minutes": 60, "next_at": 1768443600,
 "at": 1768440000, "skipped": null, "on": "Example Home",
 "networks": [
  {"bssid": "02:00:5e:00:53:60", "name": "Fern Street 4", "own": false,
   "band": "2.4", "channel": 1, "mhz": 2412, "width_mhz": 40, "middle_mhz": 2422,
   "signal_dbm": -58, "security": "WPA2", "stations": 3, "busy_pct": 23}],
 "advice": {"band": "2.4", "present": 11, "best": 1, "radar": false,
            "text": "On 2.4 GHz, channel 1 would be ...", "places": [...]}}
```

The loudest comes first. `name` is null for a network that hides it. `band` is
`2.4`, `5` or `6`, `channel` the main one; the network covers `width_mhz` around
`middle_mhz`. `security` is made of words for the owner. `stations` and
`busy_pct` are what the network says of itself, or null. `own`: it has the name
of the network that this computer is on (`on`), or comes from one of the
owner's boxes; `satellite` is then the satellite's address, null for the router.
`advice` is about 2.4 GHz only, as in the plan below, and null if nothing was
heard there.

`skipped` is `{"at": ..., "why": "a sentence"}` if the last try gave nothing;
the networks are then from the scan before. Nothing of this is saved in the
history. `enabled` is false without `[neighbours]` in the settings.

### `GET /api/neighbours/plan`
Where the router's own Wi-Fi would be best, going by the last scan. Reading it
changes nothing.

```json
{"at": 1768440000, "dfs_channels": false, "bands": [
  {"band": "2.4", "present": 6, "best": 11, "radar": false, "text": "a sentence",
   "places": [{"channel": 1, "first": 1, "last": 1, "networks": 4, "loudest_dbm": -61,
               "satellites": 0, "score": 1.84}]}]}
```

`at` is the time of the scan, null without one; `bands` is then empty. A band is
missing if nothing was heard there. `best` is the same as `present` if nothing
is clearly better: the score has to drop by 30% and by 0.15. `present` is null if
the router does not say where it is.

- 2.4 GHz: only channels 1, 6 and 11.
- 5 GHz: the router covers four channels at once, `first` to `last`, and
  `channel` is the main one. Channels 52 to 144 share the air with radar and
  count only with `dfs_channels` under `[controls]`; `radar` says that `best` is
  one of them. The router's radio also has to offer the channel.
- The link to the satellites is never part of it.

`score`: each network counts by its loudness and by how much of the place it
covers; 1 is one in the next room that covers all of it. A satellite counts like
a neighbour, once. The rules are in `src/neighbours/advice.rs`.

### `GET /api/score`
```json
{"score": 88, "deductions": [
  {"points": 12, "kind": "outages", "satellite": "00:00:5e:00:53:10",
   "text": "Upstairs was out 2 times in the last 7 days, 12 min in all"}]}
```

100 minus the points, never below 0. `score` is null while the state of the
network is unknown. `kind`: `link_rate`, `signal`, `outages`, `dark_now`.
`satellite` is the one it is about; if several are dark, the first of them.
Largest deduction first. The rules are in `src/score.rs`.

### `GET /api/actions?limit=50`
```json
{"enabled": {"disconnect": true, "reboot_satellite": false, "reboot_router": false,
             "lights": true, "ports": false, "block": true, "channels": true},
 "needs_script": false,
 "tested": {"disconnect": false, "reboot_satellite": false, "reboot_router": false,
            "lights": true, "ports": true, "block": false, "channels": false},
 "wait_until": {"router": null, "satellites": {"00:00:5e:00:53:10": 1768440300}},
 "counts": {"satellite_reboots": 1, "router_reboots": 0, "disconnects": 3, "walks_saved": 1},
 "actions": [Action, ...]}
```

Newest first; `limit` is 1 to 500. `wait_until`: a reboot is refused until
then, because one was sent a moment ago. While the router reboots, the time
given for the satellites is the latest possible one, 10 minutes. `tested`:
whether a button has been used on a real router: the one this was written on,
or, with success, this one. If not, the page says so before it asks. `needs_script`: the script on the router is too old for
lights, ports and blocking. The other buttons work with it.

The `kind` of an action is `disconnect`, `reboot_satellite`, `reboot_router`,
`lights_off`, `lights_on`, `port_off`, `port_on`, `block`, `unblock` or
`channel`. A port has no `mac`, only a `name`: "Port 3". So has a channel:
"2.4 GHz from channel 6 to channel 11".

### `GET /api/extras`
```json
{"host": {"temperature_c": 51.6, "memory_pct": 38, "disk_free_bytes": 48300000000,
          "disk_total_bytes": 62100000000},
 "printer": {"answers": true, "state": "printing", "progress_pct": 42, "remaining_s": 5340,
             "file": "cable-clip-x12"}}
```

Each is null unless `[extras]` in the settings names it. `answers` is false
for a printer that is off; the rest is then null. Read when asked, at most
every 15 seconds.

## Changing

A write must be sent as `Content-Type: application/json`, and an `Origin`
header, if there is one, must match `Host`.

### `POST /api/devices/<mac>/acknowledge`
Body `{}`. Removes the "new" badge. `200 {"ok": true}`, or `404` for a device
never seen. The badge disappears within a minute.

### `POST /api/devices/<mac>/label`
Body `{"name": "Desk lamp", "kind": "light", "owner": "Sam", "watched": true}`,
or only some of them; what is left out stays. `null` or an empty text brings
back the automatic name or kind, or takes the owner away. `200 {"ok": true}`;
it shows at once and removes the "new" badge. `400` for an unknown kind, `404`
for a device never seen. Names are cut at 64 characters.

### `POST /api/speedtest`
Body `{}`. Starts a test now. `202 {"ok": true}`; the result appears in the
list. `409` if one is running, or cannot run now, with the reason.

### `POST /api/internet-speed`, `/api/neighbours`
Body `{}`. The same for a test of the internet's speed and for a scan. The test
of the satellite link and that of the internet never run at once: the second is
a `409`.

### `POST /api/actions/disconnect`, `/reboot-satellite`, `/reboot-router`
Body `{"mac": "...", "confirm": true}`. Without `confirm`, or with a `mac` for
the router, it is a `400`. `202 {"ok": true, "id": 7}` once the action is
written down; what became of it appears in the list. `403` if the button is
turned off in the settings, `404` for a device or satellite that is not
connected or not known, `409` with the reason if it cannot be done now.

### `POST /api/actions/lights`, `/port`, `/block`
Bodies, answered like the ones above:

```json
{"on": false, "confirm": true}
{"port": 3, "on": false, "confirm": true}
{"mac": "...", "blocked": true, "confirm": true}
```

`404` for a jack the router does not have or a device never seen; the device
need not be connected. `409` for the jack to the internet, for a satellite, and
for what is so already. The router's script refuses more, because only it knows
where PhoniFi's own computer is connected; that shows as `failed` in the
list.

What is switched off or blocked is remembered. If the router forgets it, it is
done again: once the router has been up for two minutes and every poll of half
a minute says it is missing, then at most every five minutes and three times a
day. Each time is an action and an event. With the button turned off in the
settings this rests, but switching on again and allowing again always work.

### `POST /api/actions/channels`
Applies what the plan proposes. Nothing else ever changes a channel.

```json
{"confirm": true, "changes": [{"band": "2.4", "from": 6, "to": 11}]}
```

One change or two, one for each band. `202 {"ok": true, "ids": [7]}`, with one
action for each band. `400` for anything malformed. `403` if `channels` is turned
off in the settings. `409` if a change is not what the plan says now, because of
a newer scan or because the router has moved; if the script on the router is too
old, which `channels` of the radio being null also says; or within two minutes of
the last change.

Each band that has moved is an event and an alert, `channel_changed`, with the old
and the new channel. If the router does not say whether it worked, the polls do,
for up to 100 seconds. The change is not saved in the router: after a restart it
chooses by itself again, and nothing here moves it back.

## Errors
`{"ok": false, "error": "a sentence for the owner"}` with 400, 403, 404, 405,
409, 413, 415, 421 or 500. 403: the caller's address is not allowed, or a write came
from another web page. 421: the page was
opened under a name that is not this server's, or came through a proxy.
