-- What the owner calls a device and says it is. NULL: Phoniquiti's own idea.
CREATE TABLE labels (
    mac  TEXT NOT NULL PRIMARY KEY,
    name TEXT,
    kind TEXT
) STRICT, WITHOUT ROWID;
