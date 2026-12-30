//! Wrong passwords must not consume the reads of a burn-after paste (GHSA 57r9).

mod common;

use common::{Form, Server, STATUS_OK};

const PASSWORD: &str = "owner-password";
const WRONG_PASSWORD: &str = "wrong-password";
const SECRET_TEXT: &str = "read-only-once-secret";
const FILE_NAME: &str = "read-once.txt";
const WRONG_ATTEMPTS: usize = 3;
const BURN_AFTER_ONE: &str = "1";

fn burn_once() -> Form {
    Form::private(PASSWORD).text("burn_after", BURN_AFTER_ONE)
}

/// Guesses wrongly several times on `route`, then expects the paste untouched,
/// readable exactly once by the owner, and burned afterwards.
fn check_route(route: &str, form: Form, visible_to_owner: &str) {
    let server = Server::start();
    let slug = server.create(&form);
    for attempt in 1..=WRONG_ATTEMPTS {
        let reply = server.post(&format!("/{route}/{slug}"), &Form::password(WRONG_PASSWORD));
        let rows = server.stored_pastas();
        assert!(
            rows.len() == 1 && rows[0].read_count == 0,
            "wrong password #{attempt} on POST /{route} consumed a read (status {} location \
             '{}'), stored rows: {rows:?}",
            reply.status,
            reply.location()
        );
        assert!(
            !reply.text().contains(visible_to_owner),
            "wrong password #{attempt} on POST /{route} showed the paste: status {}",
            reply.status
        );
    }

    let reply = server.post(&format!("/{route}/{slug}"), &Form::password(PASSWORD));
    assert!(
        reply.status == STATUS_OK && reply.text().contains(visible_to_owner),
        "the owner's single read on POST /{route} failed: status {} location '{}'",
        reply.status,
        reply.location()
    );
    let second = server.post(&format!("/{route}/{slug}"), &Form::password(PASSWORD));
    assert!(
        !second.text().contains(visible_to_owner),
        "burn-after-1 paste was served a second time on POST /{route}"
    );
}

#[test]
fn wrong_password_on_upload_keeps_the_read() {
    check_route(
        "upload",
        burn_once().text("content", SECRET_TEXT),
        SECRET_TEXT,
    );
}

#[test]
fn wrong_password_on_short_link_keeps_the_read() {
    check_route("p", burn_once().text("content", SECRET_TEXT), SECRET_TEXT);
}

#[test]
fn wrong_password_on_raw_keeps_the_read() {
    check_route("raw", burn_once().text("content", SECRET_TEXT), SECRET_TEXT);
}

#[test]
fn wrong_password_on_file_only_paste_keeps_the_read() {
    check_route("upload", burn_once().file(FILE_NAME, b"file"), FILE_NAME);
}
