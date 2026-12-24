CREATE TABLE speed_tests (
    id              INTEGER PRIMARY KEY,
    at              INTEGER NOT NULL,
    satellite       TEXT,
    mbps            REAL,
    retransmits     INTEGER,
    seconds         REAL,
    negotiated_mbps INTEGER,
    skipped         TEXT,
    requested       INTEGER NOT NULL
) STRICT;
CREATE INDEX speed_tests_by_time ON speed_tests (at);

-- Never pruned: the page counts them.
CREATE TABLE actions (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    at          INTEGER NOT NULL,
    kind        TEXT NOT NULL,
    mac         TEXT,
    name        TEXT NOT NULL,
    outcome     TEXT NOT NULL,
    detail      TEXT,
    finished_at INTEGER,
    walk_saved  INTEGER NOT NULL
) STRICT;
CREATE INDEX actions_by_time ON actions (at);
