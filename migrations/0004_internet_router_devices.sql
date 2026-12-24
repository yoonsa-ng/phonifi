-- Whether the internet answers, by the minute, and when it did not.
CREATE TABLE internet_minutes (
    ts     INTEGER NOT NULL PRIMARY KEY,
    tries  INTEGER NOT NULL,
    failed INTEGER NOT NULL,
    ms_min REAL, ms_avg REAL, ms_max REAL
) STRICT;

CREATE TABLE internet_outages (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    started_at INTEGER NOT NULL,
    ended_at   INTEGER,
    fault      TEXT NOT NULL
) STRICT;
CREATE INDEX internet_outages_by_time ON internet_outages (started_at);

-- One minute of the router: megabits a second through its internet jack, and
-- degrees Celsius.
CREATE TABLE router_minutes (
    ts          INTEGER NOT NULL PRIMARY KEY,
    down_min    REAL, down_avg REAL, down_max REAL,
    up_min      REAL, up_avg   REAL, up_max   REAL,
    temperature REAL
) STRICT;

-- How busy a Wi-Fi chip's channel was, in percent of the time.
CREATE TABLE air_minutes (
    ts         INTEGER NOT NULL,
    chip       TEXT NOT NULL,
    own_min    REAL NOT NULL, own_avg    REAL NOT NULL, own_max    REAL NOT NULL,
    others_min REAL NOT NULL, others_avg REAL NOT NULL, others_max REAL NOT NULL,
    PRIMARY KEY (ts, chip)
) STRICT, WITHOUT ROWID;

-- Five minutes of a device that was connected. By time first, so that a round
-- of all devices goes to the same place on the card.
CREATE TABLE device_slots (
    ts         INTEGER NOT NULL,
    mac        TEXT NOT NULL,
    satellite  TEXT,
    signal_min REAL, signal_avg REAL, signal_max REAL,
    tx_bytes   INTEGER,
    rx_bytes   INTEGER,
    PRIMARY KEY (ts, mac)
) STRICT, WITHOUT ROWID;

-- What Phoniquiti last called a device, for when it is not connected.
ALTER TABLE devices ADD COLUMN name TEXT;
ALTER TABLE devices ADD COLUMN kind TEXT;
-- Since when it has been here without a break, as Phoniquiti saw it. NULL
-- while it is away. here_witnessed: Phoniquiti saw it come, or else it was
-- already there when Phoniquiti began to look.
ALTER TABLE devices ADD COLUMN here_since INTEGER;
ALTER TABLE devices ADD COLUMN here_witnessed INTEGER NOT NULL DEFAULT 0;

CREATE INDEX events_by_device ON events (mac, at);
