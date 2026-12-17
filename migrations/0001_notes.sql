CREATE TABLE note (
    id INTEGER PRIMARY KEY,
    body TEXT NOT NULL CHECK (length(trim(body)) > 0),
    created_at TEXT NOT NULL
);

CREATE INDEX note_created_at ON note (created_at DESC, id DESC);
