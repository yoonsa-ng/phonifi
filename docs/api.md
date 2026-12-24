# API

JSON over HTTP. No login: the server only answers private addresses and the
ranges in `server.allow_ranges`. Times are Unix seconds, UTC. Missing data is
`null`, never a guess. The types are in `src/model.rs`; field comments there
are part of this description.

## Reading

### `GET /health`
`200 {"ok": true, "version": "0.0.0.1"}` as long as the server runs, whatever
the router does.

### `GET /api/state`
The whole current picture (`Snapshot`). `freshness.now`, `age_s` and `stale`
are worked out for each request. When `stale` is true the rest is the last
known data and must be shown greyed out, with `freshness.error`.

```json
{
  "version": "0.0.0.1",
  "demo": false,
  "freshness": {"now": 1768440000, "last_good_poll": 1768439995, "age_s": 5,
                "stale": false, "stale_after_s": 30, "error": null, "problems": []},
  "router": {"reachable": true, "internet": true, "uptime_s": 384692, "load1": 2.4,
             "cpu_pct": 11.9, "mem_pct": 47.7},
  "satellites": [{
    "mac": "00:00:5e:00:53:10", "name": "Upstairs", "ip": "192.168.1.24",
    "model": "SXS80", "firmware": "V4.3.3.200", "state": "up", "since": 1768430000,
    "failing": [], "ping_ms": 1.7, "client_count": 5,
    "backhaul": {"tx_mbps": 1921, "rx_mbps": 1921, "ceiling_mbps": 2402, "rssi_dbm": -50,
                 "snr_db": 42, "channel": 157, "width_mhz": 80, "streams_tx": 4,
                 "streams_rx": 4, "connected_s": 6520}
  }],
  "clients": [{
    "mac": "00:00:5e:00:53:21", "name": "Living room TV", "name_source": "alias",
    "ip": "192.168.1.60", "model": null, "kind": "TV", "satellite": "00:00:5e:00:53:10",
    "link": "wifi", "band": "5", "tx_mbps": 866, "rx_mbps": 866, "signal_dbm": null,
    "signal_score": 56, "connected_s": 6600, "tx_bytes": null, "rx_bytes": null,
    "is_new": false, "private_mac": false, "first_seen": 1768000000
  }]
}
```

- `state`: `up`, `degraded`, `hung`, `down`, `unknown`.
- `failing`: any of `backhaul`, `ping`, `canary`.
- `name_source`: `alias`, `router`, `dhcp`, `mac`.
- Clients are sorted by name. A satellite is not a client.

### `GET /api/history/backhaul?satellite=<mac>&hours=24`
`{"satellite": "...", "step_s": 60, "points": [BackhaulMinute, ...]}`, oldest
first. `hours` is 1 to 720. More than 1500 points are merged into equal steps
(`step_s` says how long): lowest `min`, highest `max`, `avg` weighted by
`samples`, worst state. Minutes without data are left out, not filled in.

### `GET /api/outages?days=30`
`days` is 1 to 3650. `{"outages": [Outage, ...]}`, newest first. `ended_at` is null while it lasts.

### `GET /api/events?limit=100`
`{"events": [Event, ...]}`, newest first. `limit` is 1 to 500.

## Changing

A write must be sent as `Content-Type: application/json`, and an `Origin`
header, if there is one, must match `Host`.

### `POST /api/devices/<mac>/acknowledge`
Body `{}`. Removes the "new" badge. `200 {"ok": true}`, or `404` for a device
never seen. The badge disappears with the next poll.

## Errors
`{"ok": false, "error": "a sentence for the owner"}` with 400, 403, 404, 405,
413, 415, 421 or 500. 403: the caller's address is not allowed, or a write came
from another web page. 421: the page was
opened under a name that is not this server's, or came through a proxy.

## Reserved for later
`/api/score`, `/api/speedtest`, `/api/actions/*`.
