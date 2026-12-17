ALTER TABLE inbox ADD COLUMN said INTEGER NOT NULL DEFAULT 0 CHECK (said IN (0, 1));
ALTER TABLE inbox ADD COLUMN finished INTEGER NOT NULL DEFAULT 0 CHECK (finished IN (0, 1));
UPDATE inbox SET said = (action = 'respond'), finished = (action = 'ack');
ALTER TABLE inbox DROP COLUMN action;
ALTER TABLE inbox DROP COLUMN seen;
ALTER TABLE inbox RENAME COLUMN since TO at;
