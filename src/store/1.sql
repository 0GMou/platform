CREATE TABLE settings (
    name TEXT PRIMARY KEY,
    value TEXT NOT NULL
) STRICT;

CREATE TABLE catalogs (
    key TEXT PRIMARY KEY,
    address TEXT NOT NULL UNIQUE,
    added_at INTEGER NOT NULL,
    refreshed_at INTEGER,
    problem TEXT
) STRICT;

-- Every certification that has been in the library. The progress stays when it is removed.
CREATE TABLE certifications (
    key TEXT PRIMARY KEY,
    catalog TEXT NOT NULL,
    id TEXT NOT NULL,
    title TEXT NOT NULL,
    -- Language chosen for its content, or null to use that of the interface.
    language TEXT,
    in_library INTEGER NOT NULL
) STRICT;

CREATE TABLE lessons_read (
    certification TEXT NOT NULL REFERENCES certifications (key),
    lesson TEXT NOT NULL,
    read_at INTEGER NOT NULL,
    PRIMARY KEY (certification, lesson)
) STRICT;

-- An attempt keeps its own copy of the content, with its generated values. It can be repeated and
-- reviewed even if the certification changes or is removed.
CREATE TABLE attempts (
    id INTEGER PRIMARY KEY,
    certification TEXT NOT NULL REFERENCES certifications (key),
    kind TEXT NOT NULL,
    source TEXT NOT NULL,
    version TEXT NOT NULL,
    language TEXT NOT NULL,
    seed INTEGER NOT NULL,
    content TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    finished_at INTEGER,
    points REAL,
    maximum REAL
) STRICT;

CREATE INDEX attempts_of_certification ON attempts (certification, kind, source);

CREATE TABLE answers (
    attempt INTEGER NOT NULL REFERENCES attempts (id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    question TEXT NOT NULL,
    revision INTEGER NOT NULL,
    answer TEXT NOT NULL,
    fraction REAL NOT NULL,
    answered_at INTEGER NOT NULL,
    PRIMARY KEY (attempt, position)
) STRICT;

CREATE TABLE activity (
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL,
    subject TEXT NOT NULL,
    state TEXT NOT NULL,
    problem TEXT,
    log TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    finished_at INTEGER
) STRICT;
