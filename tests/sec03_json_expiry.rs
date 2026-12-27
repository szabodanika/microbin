//! Issues #316 / #347: with the JSON database, removing an expired or burned
//! paste panics while the paste lock is held and the whole server stays broken.

mod common;

use common::{Form, Server};

const JSON_DB: &[(&str, &str)] = &[("MICROBIN_JSON_DB", "true")];
const DATABASE_PATH: &str = "pasta_data/database.json";
const MARKER: &str = "sec03-doomed-paste";
const ATTACHMENT: &str = "doomed.txt";
const PAST_TIMESTAMP: i64 = 1;

fn doomed_paste() -> Form {
    Form::new()
        .text("content", MARKER)
        .file(ATTACHMENT, b"attachment of a doomed paste")
}

fn database(server: &Server) -> String {
    std::fs::read_to_string(server.work_dir().join(DATABASE_PATH)).expect("json database")
}

/// The request that triggers the cleanup succeeds, the paste is gone from the
/// page, the database and the disk, and the server keeps working.
fn assert_removed_cleanly(server: &Server, slug: &str) {
    let listing = server.try_get("/list").unwrap_or_else(|error| {
        panic!(
            "GET /list dropped while removing {slug}: {error}\nserver log:\n{}",
            server.log()
        )
    });
    assert_eq!(
        listing.status,
        200,
        "GET /list while removing {slug}\nserver log:\n{}",
        server.log()
    );
    assert!(
        !listing.text().contains(slug),
        "dead paste {slug} is still listed"
    );
    assert!(
        !database(server).contains(MARKER),
        "dead paste is still in {DATABASE_PATH}: {}",
        database(server)
    );
    assert!(
        !server.data_dir().join("attachments").join(slug).exists(),
        "attachment directory of {slug} was not removed"
    );
    let raw = server.get(&format!("/raw/{slug}"));
    assert_eq!(raw.status, 404, "dead paste still served: {}", raw.text());

    let next = server.create(&Form::new().text("content", "after the cleanup"));
    let raw = server.get(&format!("/raw/{next}"));
    assert_eq!(raw.text(), "after the cleanup", "status {}", raw.status);
    assert!(
        !server.log().contains("panicked"),
        "server panicked:\n{}",
        server.log()
    );
}

#[test]
fn burned_paste_is_removed_without_panic() {
    let server = Server::start_with(JSON_DB);
    let slug = server.create(&doomed_paste().text("burn_after", "1"));

    let first = server.get(&format!("/raw/{slug}"));
    assert_eq!(first.text(), MARKER, "the single allowed read failed");

    assert_removed_cleanly(&server, &slug);
}

#[test]
fn expired_paste_is_removed_without_panic() {
    let mut server = Server::start_with(JSON_DB);
    let slug = server.create(&doomed_paste());

    // age the paste on disk instead of waiting a minute for the shortest expiry
    let mut pastas: serde_json::Value =
        serde_json::from_str(&database(&server)).expect("database is JSON");
    pastas[0]["expiration"] = PAST_TIMESTAMP.into();
    std::fs::write(server.work_dir().join(DATABASE_PATH), pastas.to_string())
        .expect("rewrite database");
    server.restart();

    assert_removed_cleanly(&server, &slug);
}
