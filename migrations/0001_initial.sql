-- Times are Unix seconds, UTC. MAC addresses are text, lower case with colons.

-- created_at: when the first devices were noted.
CREATE TABLE meta (
    key   TEXT NOT NULL PRIMARY KEY,
    value INTEGER NOT NULL
) STRICT, WITHOUT ROWID;

-- One minute of one satellite's link, stored in the order it is read.
CREATE TABLE minutes (
    satellite TEXT NOT NULL,
    ts        INTEGER NOT NULL,
    state     TEXT NOT NULL,
    tx_min    REAL, tx_avg   REAL, tx_max   REAL,
    rx_min    REAL, rx_avg   REAL, rx_max   REAL,
    rssi_min  REAL, rssi_avg REAL, rssi_max REAL,
    snr_min   REAL, snr_avg  REAL, snr_max  REAL,
    samples   INTEGER NOT NULL,
    PRIMARY KEY (satellite, ts)
) STRICT, WITHOUT ROWID;

-- AUTOINCREMENT: an id the poller still holds is never given to another row.
CREATE TABLE outages (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    satellite   TEXT NOT NULL,
    kind        TEXT NOT NULL,
    started_at  INTEGER NOT NULL,
    ended_at    INTEGER,
    aftershocks INTEGER NOT NULL,
    dark_s      INTEGER NOT NULL,
    requested   INTEGER NOT NULL
) STRICT;
CREATE INDEX outages_by_satellite ON outages (satellite, started_at);

CREATE TABLE events (
    id   INTEGER PRIMARY KEY,
    at   INTEGER NOT NULL,
    kind TEXT NOT NULL,
    mac  TEXT,
    text TEXT NOT NULL
) STRICT;
CREATE INDEX events_by_time ON events (at);

CREATE TABLE devices (
    mac             TEXT NOT NULL PRIMARY KEY,
    first_seen      INTEGER NOT NULL,
    last_seen       INTEGER NOT NULL,
    is_new          INTEGER NOT NULL,
    acknowledged_at INTEGER
) STRICT, WITHOUT ROWID;
