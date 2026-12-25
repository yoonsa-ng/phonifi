-- How fast the internet was, or why nobody knows.
CREATE TABLE internet_speeds (
    id        INTEGER PRIMARY KEY,
    at        INTEGER NOT NULL,
    down_mbps REAL,
    up_mbps   REAL,
    ms        REAL,
    bytes     INTEGER,
    skipped   TEXT,
    requested INTEGER NOT NULL
) STRICT;
CREATE INDEX internet_speeds_by_time ON internet_speeds (at);
