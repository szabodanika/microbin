//! Text fields are decoded with `from_utf8(chunk).unwrap()`: invalid bytes, or a
//! multibyte character split between two network reads, panic the request.

mod common;

use std::io::Write;
use std::time::Duration;

use common::{multipart_head, read_response, Form, Reply, Server};

const GARBAGE: &[u8] = &[0xff, 0xfe, 0x80];
const ORIGINAL: &str = "sec06-original";
/// Every split is made between the two bytes of `é`.
const SPLIT_CHAR: &str = "é";
/// Long enough for the server to consume the first part as its own chunk.
const CHUNK_GAP: Duration = Duration::from_millis(150);

/// Sends each field filled with invalid UTF-8; each must be refused with a 4xx.
fn assert_garbage_rejected(server: &Server, path: &str, fields: &[&str]) {
    let mut failures = Vec::new();
    for field in fields {
        match server.try_post(path, &Form::new().bytes(field, GARBAGE)) {
            Ok(reply) if (400..500).contains(&reply.status) => {}
            Ok(reply) => failures.push(format!("{path} `{field}`: status {}", reply.status)),
            Err(error) => failures.push(format!("{path} `{field}`: connection dropped: {error}")),
        }
    }
    assert!(
        failures.is_empty(),
        "invalid UTF-8 must give a 4xx:\n{}\nserver log:\n{}",
        failures.join("\n"),
        server.log()
    );
    assert!(server.is_alive(), "server died:\n{}", server.log());
}

/// Posts `form` in pieces so that every `é` arrives in two separate reads.
fn post_split(server: &Server, path: &str, form: &Form) -> Reply {
    let body = form.body();
    let cuts: Vec<usize> = body
        .windows(SPLIT_CHAR.len())
        .enumerate()
        .filter(|(_, window)| *window == SPLIT_CHAR.as_bytes())
        .map(|(start, _)| start + 1)
        .collect();
    assert!(!cuts.is_empty(), "the form holds nothing to split");

    let mut stream = server.connect();
    stream
        .write_all(multipart_head(path, body.len()).as_bytes())
        .expect("send headers");
    let mut sent = 0;
    for end in cuts.into_iter().chain([body.len()]) {
        std::thread::sleep(CHUNK_GAP);
        // a server that already gave up is reported by the read below
        let _ = stream.write_all(&body[sent..end]);
        sent = end;
    }
    read_response(&mut stream).unwrap_or_else(|error| {
        panic!(
            "POST {path} with a split character got no response: {error}\nserver log:\n{}",
            server.log()
        )
    })
}

fn slug_from_auth_redirect(reply: &Reply) -> String {
    let location = reply.location();
    assert!(
        reply.status == 302 && location.ends_with("/success"),
        "private upload failed: {} {location:?}",
        reply.status
    );
    location
        .trim_end_matches("/success")
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_string()
}

fn unlock(server: &Server, slug: &str, password: &str) -> Reply {
    server.post(
        &format!("/raw/{slug}"),
        &Form::new().text("password", password),
    )
}

#[test]
fn garbage_upload_fields_are_rejected() {
    let server = Server::start();
    assert_garbage_rejected(
        &server,
        "/upload",
        &[
            "uploader_password",
            "random_key",
            "privacy",
            "plain_key",
            "encrypted_random_key",
            "expiration",
            "burn_after",
            "content",
            "syntax_highlight",
        ],
    );
}

#[test]
fn garbage_admin_fields_are_rejected() {
    let server = Server::start();
    assert_garbage_rejected(&server, "/admin", &["username", "password"]);
}

#[test]
fn garbage_edit_fields_are_rejected() {
    let server = Server::start();
    let slug = server.create(&Form::new().text("content", ORIGINAL));

    assert_garbage_rejected(&server, &format!("/edit/{slug}"), &["content", "password"]);
    assert_garbage_rejected(&server, &format!("/edit_private/{slug}"), &["password"]);
    assert_garbage_rejected(
        &server,
        &format!("/submit_edit_private/{slug}"),
        &["content", "password"],
    );

    let raw = server.get(&format!("/raw/{slug}"));
    assert_eq!(raw.text(), ORIGINAL, "a rejected edit changed the paste");
}

#[test]
fn split_content_and_highlight_survive() {
    let server = Server::start();
    let form = Form::new()
        .text("content", "café crème")
        .text("syntax_highlight", "é");

    let reply = post_split(&server, "/upload", &form);

    assert_eq!(reply.status, 302, "upload: {}", reply.text());
    let slug = reply.location().rsplit('/').next().unwrap_or_default();
    assert_eq!(server.get(&format!("/raw/{slug}")).text(), "café crème");
}

#[test]
fn split_uploader_password_is_accepted() {
    let server = Server::start_with(&[
        ("MICROBIN_READONLY", "true"),
        ("MICROBIN_UPLOADER_PASSWORD", "pässwérd"),
    ]);
    let form = Form::new()
        .text("content", ORIGINAL)
        .text("uploader_password", "pässwérd");

    let reply = post_split(&server, "/upload", &form);

    assert!(
        reply.status == 302 && !reply.location().contains("incorrect"),
        "correct uploader password refused: {} {:?}",
        reply.status,
        reply.location()
    );
}

/// The whole key, not just its last chunk, must encrypt the paste.
fn assert_split_key_unlocks(privacy: &str, key_field: &str) {
    let server = Server::start();
    let form = Form::new()
        .text("privacy", privacy)
        .text("content", ORIGINAL)
        .text(key_field, "secret-kéy");

    let slug = slug_from_auth_redirect(&post_split(&server, "/upload", &form));

    let raw = unlock(&server, &slug, "secret-kéy");
    assert_eq!(
        raw.text(),
        ORIGINAL,
        "`{key_field}` did not survive the split: status {} location {:?}",
        raw.status,
        raw.location()
    );
}

#[test]
fn split_plain_key_survives() {
    assert_split_key_unlocks("private", "plain_key");
}

#[test]
fn split_random_key_survives() {
    assert_split_key_unlocks("secret", "random_key");
}

#[test]
fn split_encrypted_random_key_survives() {
    let server = Server::start();
    let form = Form::new()
        .text("privacy", "secret")
        .text("content", ORIGINAL)
        .text("random_key", "key")
        .text("encrypted_random_key", "wrapped-kéy-blob");

    let slug = slug_from_auth_redirect(&post_split(&server, "/upload", &form));

    let page = server.get(&format!("/auth/{slug}")).text();
    assert!(
        page.contains("\"wrapped-kéy-blob\""),
        "stored encrypted key was damaged by the split:\n{page}"
    );
}

#[test]
fn split_admin_credentials_are_accepted() {
    let server = Server::start_with(&[
        ("MICROBIN_ADMIN_USERNAME", "ádmin-é"),
        ("MICROBIN_ADMIN_PASSWORD", "pässwérd"),
    ]);
    let form = Form::new()
        .text("username", "ádmin-é")
        .text("password", "pässwérd");

    let reply = post_split(&server, "/admin", &form);

    assert_eq!(
        reply.status,
        200,
        "correct admin login refused: location {:?}",
        reply.location()
    );
}

#[test]
fn split_edit_content_survives() {
    let server = Server::start();
    let slug = server.create(&Form::new().text("content", ORIGINAL));
    let form = Form::new().text("content", "édité");

    let reply = post_split(&server, &format!("/edit/{slug}"), &form);

    assert_eq!(reply.status, 302, "edit: {}", reply.text());
    assert_eq!(server.get(&format!("/raw/{slug}")).text(), "édité");
}

#[test]
fn split_edit_passwords_are_accepted() {
    let server = Server::start();
    let upload = server.post(
        "/upload",
        &Form::new()
            .text("privacy", "private")
            .text("content", ORIGINAL)
            .text("plain_key", "secret-kéy"),
    );
    let slug = slug_from_auth_redirect(&upload);
    let password = Form::new().text("password", "secret-kéy");

    let page = post_split(&server, &format!("/edit_private/{slug}"), &password);
    assert!(
        page.text().contains(ORIGINAL),
        "edit_private refused the split password: {} {:?}",
        page.status,
        page.location()
    );

    let form = password.text("content", "replaced");
    let reply = post_split(&server, &format!("/submit_edit_private/{slug}"), &form);
    let raw = unlock(&server, &slug, "secret-kéy");
    assert_eq!(
        raw.text(),
        "replaced",
        "submit_edit_private: {} {:?}",
        reply.status,
        reply.location()
    );
}
