CREATE TABLE open_workspaces (
    workspace TEXT PRIMARY KEY
) STRICT;

CREATE TABLE sandboxes (
    id         TEXT PRIMARY KEY,
    workspace  TEXT NOT NULL,
    account    TEXT,
    session    TEXT UNIQUE,  -- sessionsAreTheirOwn; none is a shell
    running    INTEGER NOT NULL CHECK (running IN (0, 1)),
    running_in TEXT GENERATED ALWAYS AS (CASE WHEN running THEN workspace END) REFERENCES open_workspaces,  -- sandboxInsideWorkspace
    CHECK ((account IS NULL) = (session IS NULL)),
    CHECK (running OR session IS NOT NULL)
) STRICT;
CREATE UNIQUE INDEX one_agent ON sandboxes (workspace) WHERE session IS NOT NULL;  -- agentsAreAlone

INSERT INTO open_workspaces SELECT 'workspaces/' || work FROM workspaces;
INSERT INTO open_workspaces VALUES ('desk');

INSERT INTO sandboxes (id, workspace, account, session, running)
    SELECT ifnull(running.sandbox, lower(hex(randomblob(4)))), 'workspaces/' || sessions.work, 'claude', sessions.id, running.sandbox IS NOT NULL
    FROM sessions LEFT JOIN running ON running.work = sessions.work;
INSERT INTO sandboxes (id, workspace, account, session, running)
    SELECT ifnull(sandbox, lower(hex(randomblob(4)))), 'desk', 'claude', session, sandbox IS NOT NULL FROM desk;
INSERT INTO sandboxes (id, workspace, running) SELECT sandbox, 'workspaces/' || work, 1 FROM shells;

DROP TABLE shells;
DROP TABLE running;
DROP TABLE sessions;
DROP TABLE workspaces;
DROP TABLE desk;
