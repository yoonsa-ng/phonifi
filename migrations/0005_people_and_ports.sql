-- How each device was connected, so that the map can be drawn as it was at
-- any moment. NULL: saved by an older version.
ALTER TABLE device_slots ADD COLUMN link TEXT;
ALTER TABLE device_slots ADD COLUMN band TEXT;
ALTER TABLE device_slots ADD COLUMN port INTEGER;

-- Whose device it is, and whether its absence is worth a warning. The owner
-- says both.
ALTER TABLE labels ADD COLUMN owner TEXT;
ALTER TABLE labels ADD COLUMN watched INTEGER NOT NULL DEFAULT 0;
