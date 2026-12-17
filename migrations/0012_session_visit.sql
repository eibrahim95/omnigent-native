CREATE TABLE session_visit (
    server TEXT NOT NULL,
    session_id TEXT NOT NULL,
    visited_at INTEGER NOT NULL,
    PRIMARY KEY (server, session_id)
);
