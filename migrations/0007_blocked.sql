-- What the owner switched off: 'lights', 'port 3', or the address of a device
-- that is blocked. The router forgets this when it restarts. The name is the
-- device's at that time.
CREATE TABLE switched_off (
    what  TEXT NOT NULL PRIMARY KEY,
    name  TEXT,
    since INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
