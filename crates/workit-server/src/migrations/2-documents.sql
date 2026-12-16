CREATE TABLE documents (
    work TEXT NOT NULL REFERENCES works,
    name TEXT NOT NULL,
    at   TEXT NOT NULL,
    body TEXT NOT NULL,
    PRIMARY KEY (work, name)
) STRICT;
