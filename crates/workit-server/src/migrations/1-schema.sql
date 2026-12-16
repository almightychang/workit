CREATE TABLE projects (
    id   TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    url  TEXT NOT NULL
) STRICT;

CREATE TABLE works (
    id      TEXT PRIMARY KEY,
    project TEXT NOT NULL REFERENCES projects,  -- projectsAreKnown
    status  TEXT NOT NULL
) STRICT;

CREATE TABLE versions (
    work     TEXT NOT NULL REFERENCES works,
    revision INTEGER NOT NULL CHECK (revision > 0),
    at       TEXT NOT NULL,
    status   TEXT NOT NULL,
    project  TEXT NOT NULL REFERENCES projects,
    title    TEXT NOT NULL,
    created  TEXT NOT NULL,
    body     TEXT NOT NULL,
    PRIMARY KEY (work, revision)
) STRICT;

CREATE TABLE version_relations (
    work     TEXT NOT NULL,
    revision INTEGER NOT NULL,
    kind     TEXT NOT NULL,
    target   TEXT NOT NULL,
    PRIMARY KEY (work, revision, kind, target),
    FOREIGN KEY (work, revision) REFERENCES versions
) STRICT;

CREATE TABLE relations (
    work   TEXT NOT NULL REFERENCES works,
    kind   TEXT NOT NULL,
    target TEXT NOT NULL REFERENCES works,  -- allTargetsExist
    PRIMARY KEY (work, kind, target)
) STRICT;

CREATE TABLE sessions (
    work TEXT PRIMARY KEY REFERENCES works,
    id   TEXT NOT NULL UNIQUE  -- sessionsAreTheirOwn
) STRICT;

CREATE TABLE workspaces (
    work TEXT PRIMARY KEY REFERENCES works
) STRICT;

CREATE TABLE running (
    work    TEXT PRIMARY KEY REFERENCES sessions,  -- runningIsRecorded
    sandbox TEXT NOT NULL UNIQUE,
    FOREIGN KEY (work) REFERENCES workspaces  -- sandboxInsideWorkspace
) STRICT;

CREATE TABLE shells (
    sandbox TEXT PRIMARY KEY,
    work    TEXT NOT NULL REFERENCES workspaces  -- sandboxInsideWorkspace
) STRICT;

CREATE TABLE desk (
    one     INTEGER PRIMARY KEY CHECK (one = 1),
    session TEXT NOT NULL,  -- runningIsRecorded
    sandbox TEXT
) STRICT;

CREATE TABLE links (
    work TEXT NOT NULL REFERENCES works,
    thread TEXT NOT NULL,
    PRIMARY KEY (work, thread)
) STRICT;

CREATE TABLE inbox (
    work   TEXT PRIMARY KEY REFERENCES works,
    action TEXT NOT NULL,
    since  TEXT NOT NULL,
    seen   INTEGER NOT NULL CHECK (seen IN (0, 1))
) STRICT;

CREATE TABLE inbox_updates (
    work   TEXT NOT NULL REFERENCES inbox,
    thread TEXT NOT NULL,
    change TEXT NOT NULL
) STRICT;

CREATE TABLE snapshots (
    thread   TEXT PRIMARY KEY,
    title    TEXT NOT NULL,
    state    TEXT NOT NULL,
    updated  TEXT NOT NULL,
    comments INTEGER NOT NULL CHECK (comments >= 0),
    checks   TEXT
) STRICT;

CREATE TABLE changes (
    thread TEXT NOT NULL,
    at     TEXT NOT NULL,
    change TEXT NOT NULL
) STRICT;
