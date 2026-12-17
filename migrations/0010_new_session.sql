CREATE TABLE recent_workspace (
    server TEXT NOT NULL,
    host TEXT NOT NULL,
    path TEXT NOT NULL,
    used_at INTEGER NOT NULL,
    PRIMARY KEY (server, host, path)
);

CREATE TABLE new_session_choice (
    server TEXT PRIMARY KEY,
    host TEXT,
    agent TEXT
);
