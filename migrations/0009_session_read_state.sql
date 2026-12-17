CREATE TABLE session_read_state (
    server TEXT NOT NULL,
    viewer TEXT NOT NULL,
    session TEXT NOT NULL,
    last_seen INTEGER NOT NULL,
    unread INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (server, viewer, session)
);
