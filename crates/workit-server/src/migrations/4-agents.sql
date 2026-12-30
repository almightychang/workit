CREATE TABLE agents (
    id       TEXT PRIMARY KEY,
    work     TEXT UNIQUE REFERENCES works,  -- agentsAreAlone; none is the Desk's
    account  TEXT NOT NULL,
    session  TEXT NOT NULL UNIQUE,  -- sessionsAreTheirOwn
    sandbox  TEXT UNIQUE,
    worktree TEXT GENERATED ALWAYS AS (iif(sandbox IS NULL, NULL, work)) STORED REFERENCES workspaces  -- sandboxInsideWorkspace
) STRICT;
CREATE UNIQUE INDEX the_desks_agent ON agents (work IS NULL) WHERE work IS NULL;  -- agentsAreAlone

INSERT INTO agents (id, work, account, session, sandbox)
SELECT lower(hex(randomblob(4))), sessions.work, 'claude', sessions.id, running.sandbox
FROM sessions LEFT JOIN running ON running.work = sessions.work;
INSERT INTO agents (id, account, session, sandbox)
SELECT lower(hex(randomblob(4))), 'claude', session, sandbox FROM desk;

DROP TABLE running;
DROP TABLE sessions;
DROP TABLE desk;
