CREATE TABLE new_session_model (
    server TEXT NOT NULL,
    harness TEXT NOT NULL,
    model TEXT,
    routing INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (server, harness)
);
