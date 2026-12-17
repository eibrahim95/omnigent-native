CREATE TABLE new_session_agent_sdk (
    server TEXT NOT NULL,
    agent TEXT NOT NULL,
    harness TEXT NOT NULL,
    PRIMARY KEY (server, agent)
);
