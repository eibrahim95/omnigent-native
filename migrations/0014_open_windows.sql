CREATE TABLE open_window (
    position INTEGER PRIMARY KEY,
    kind TEXT NOT NULL,
    server TEXT,
    session TEXT,
    x REAL,
    y REAL,
    width REAL,
    height REAL,
    maximized INTEGER NOT NULL DEFAULT 0
);
