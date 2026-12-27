//! Routes without a password prompt must give out nothing about private pastes:
//! no file names, ciphertext or files (GHSA f3rg, 6jc5).

mod common;

use common::{Form, Reply, Server, STATUS_FOUND, STATUS_OK};

const PASSWORD: &str = "owner-password";
const RANDOM_KEY: &str = "k3y0fth3s3cr3tpa";
const FIRST_FILE: &str = "salary-list.txt";
const SECOND_FILE: &str = "passport-scan.txt";
const FIRST_BYTES: &[u8] = b"first confidential file";
const SECOND_BYTES: &[u8] = b"second confidential file";
const PRIVATE_URL: &str = "https://example.com/private-destination";

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

/// Stored ciphertext of an encrypted attachment.
fn ciphertext(server: &Server, slug: &str, filename: &str) -> Vec<u8> {
    let path = server.attachment_path(slug, &format!("{filename}.enc"));
    std::fs::read(&path).unwrap_or_else(|error| panic!("no ciphertext at {path:?}: {error}"))
}

fn assert_archive_reveals_nothing(server: &Server, slug: &str, files: &[&str]) {
    let reply = server.get(&format!("/archive/{slug}"));
    let mut leaks = Vec::new();
    for file in files {
        if contains(&reply.body, file.as_bytes()) {
            leaks.push(format!("file name '{file}'"));
        }
        if contains(&reply.body, &ciphertext(server, slug, file)) {
            leaks.push(format!("ciphertext of '{file}'"));
        }
    }
    assert!(
        reply.status != STATUS_OK && leaks.is_empty(),
        "GET /archive/{slug} without a password answered {} ({}, {} bytes) and leaked: {}",
        reply.status,
        reply.header("content-type"),
        reply.body.len(),
        leaks.join(", ")
    );
}

fn assert_owner_downloads(server: &Server, slug: &str, password: &str) {
    for (file, bytes) in [(FIRST_FILE, FIRST_BYTES), (SECOND_FILE, SECOND_BYTES)] {
        let reply = server.post(
            &format!("/secure_file/{slug}?fname={file}"),
            &Form::password(password),
        );
        assert!(
            reply.status == STATUS_OK && reply.body == bytes,
            "owner could not download '{file}': status {} body {}",
            reply.status,
            reply.text()
        );
    }
}

fn two_files(form: Form) -> Form {
    form.file(FIRST_FILE, FIRST_BYTES)
        .file(SECOND_FILE, SECOND_BYTES)
}

#[test]
fn archive_of_private_paste_needs_password() {
    let server = Server::start();
    let slug = server.create(&two_files(Form::private(PASSWORD)));
    assert_archive_reveals_nothing(&server, &slug, &[FIRST_FILE, SECOND_FILE]);
    assert_owner_downloads(&server, &slug, PASSWORD);
}

#[test]
fn archive_of_private_single_file_paste_needs_password() {
    let server = Server::start();
    let slug = server.create(&Form::private(PASSWORD).file(FIRST_FILE, FIRST_BYTES));
    assert_archive_reveals_nothing(&server, &slug, &[FIRST_FILE]);
}

#[test]
fn archive_of_secret_paste_needs_password() {
    let server = Server::start();
    let slug = server.create(&two_files(Form::secret(RANDOM_KEY)));
    assert_archive_reveals_nothing(&server, &slug, &[FIRST_FILE, SECOND_FILE]);
    assert_owner_downloads(&server, &slug, RANDOM_KEY);
}

#[test]
fn archive_of_public_paste_still_downloads() {
    let server = Server::start();
    let slug = server.create(&two_files(Form::new().text("privacy", "public")));
    let reply = server.get(&format!("/archive/{slug}"));
    assert!(
        reply.status == STATUS_OK
            && contains(&reply.body, FIRST_BYTES)
            && contains(&reply.body, SECOND_BYTES),
        "public archive must still download, got status {} with {} bytes",
        reply.status,
        reply.body.len()
    );
}

fn assert_redirect_reveals_nothing(server: &Server, route: &str, slug: &str, stored: &str) {
    let reply: Reply = server.get(&format!("/{route}/{slug}"));
    let location = reply.location();
    assert!(
        !location.contains(stored)
            && !location.contains(PRIVATE_URL)
            && !contains(&reply.body, stored.as_bytes())
            && !contains(&reply.body, PRIVATE_URL.as_bytes()),
        "GET /{route}/{slug} without a password gave out the private content: status {} \
         location '{location}' (stored ciphertext '{stored}')",
        reply.status
    );
}

#[test]
fn url_redirects_of_private_url_paste_need_password() {
    let server = Server::start();
    let slug = server.create(&Form::private(PASSWORD).text("content", PRIVATE_URL));
    let stored = server.stored_pastas()[0].content.clone();
    assert_ne!(stored, PRIVATE_URL, "private URL must be stored encrypted");
    for route in ["url", "u"] {
        assert_redirect_reveals_nothing(&server, route, &slug, &stored);
    }
    let reply = server.post(&format!("/raw/{slug}"), &Form::password(PASSWORD));
    assert!(
        reply.status == STATUS_OK && reply.text() == PRIVATE_URL,
        "owner could not read the private URL: status {} body {}",
        reply.status,
        reply.text()
    );
}

#[test]
fn short_url_redirect_of_private_file_paste_gives_nothing() {
    let server = Server::start();
    let slug = server.create(&Form::private(PASSWORD).file(FIRST_FILE, FIRST_BYTES));
    for route in ["url", "u"] {
        let reply = server.get(&format!("/{route}/{slug}"));
        assert!(
            !contains(&reply.body, FIRST_FILE.as_bytes())
                && !contains(&reply.body, &ciphertext(&server, &slug, FIRST_FILE))
                && !reply.location().contains(FIRST_FILE),
            "GET /{route}/{slug} gave out the private file: status {} location '{}'",
            reply.status,
            reply.location()
        );
    }
}

#[test]
fn url_redirects_of_public_url_paste_still_work() {
    let server = Server::start();
    let slug = server.create(&Form::new().text("content", PRIVATE_URL));
    for route in ["url", "u"] {
        let reply = server.get(&format!("/{route}/{slug}"));
        assert!(
            reply.status == STATUS_FOUND && reply.location() == PRIVATE_URL,
            "public GET /{route} must redirect, got status {} location '{}'",
            reply.status,
            reply.location()
        );
    }
}
