//! Issues #349 / #346: the SQLite loader read columns by position, so attachments
//! and the paste type were mixed up after a restart.

mod common;

use common::{Form, Server};
use rusqlite::Connection;

#[test]
fn attachments_and_listing_survive_a_restart() {
    let mut server = Server::start();
    let slug = server.create(
        &Form::new()
            .text("content", "restart-marker")
            .file("first.txt", b"one")
            .file("second.txt", b"two"),
    );

    server.restart();

    let page = server.get(&format!("/upload/{slug}")).text();
    assert!(page.contains("first.txt"), "first file lost:\n{page}");
    assert!(page.contains("second.txt"), "attachment lost:\n{page}");
    let list = server.get("/list").text();
    assert!(list.contains(&slug), "paste missing from /list:\n{list}");
}

/// Databases created before `attachments` existed gained it as the last column.
#[test]
fn upgraded_database_with_appended_column_loads() {
    let mut server = Server::start();
    let database = server.data_dir().join("database.sqlite");
    let connection = Connection::open(database).expect("open database");
    connection
        .execute_batch(
            "DROP TABLE IF EXISTS pasta;
             CREATE TABLE pasta (
                id INTEGER PRIMARY KEY, content TEXT NOT NULL, file_name TEXT,
                file_size INTEGER, extension TEXT NOT NULL, read_only INTEGER NOT NULL,
                private INTEGER NOT NULL, editable INTEGER NOT NULL,
                encrypt_server INTEGER NOT NULL, encrypt_client INTEGER NOT NULL,
                encrypted_key TEXT, created INTEGER NOT NULL, expiration INTEGER NOT NULL,
                last_read INTEGER NOT NULL, read_count INTEGER NOT NULL,
                burn_after_reads INTEGER NOT NULL, pasta_type TEXT NOT NULL
             );
             ALTER TABLE pasta ADD COLUMN attachments TEXT;
             INSERT INTO pasta VALUES (5, 'old-row', '', 0, '', 0, 0, 1, 0, 0, '',
                1, 0, strftime('%s','now'), 0, 0, 'text', NULL);",
        )
        .expect("build old schema");
    drop(connection);

    server.restart();

    let list = server.get("/list").text();
    assert!(
        list.contains("/upload/emu"),
        "old paste missing from /list:\n{list}\n{}",
        server.log()
    );
    let page = server.get("/upload/emu").text();
    assert!(page.contains("old-row"), "old paste unreadable:\n{page}");
}
