CREATE TABLE project_folder (
    server TEXT NOT NULL,
    project TEXT NOT NULL,
    open INTEGER NOT NULL,
    PRIMARY KEY (server, project)
);
