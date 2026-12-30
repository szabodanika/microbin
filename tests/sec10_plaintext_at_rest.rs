//! Using the right password must never leave the plaintext of an encrypted paste
//! in the database (GHSA fw5h, fgpp), and the password must keep working after a
//! restart.

mod common;

use common::{Form, Server, STATUS_OK};

const PASSWORD: &str = "owner-password";
const RANDOM_KEY: &str = "k3y0fth3s3cr3tpa";
const SECRET_TEXT: &str = "plaintext-that-must-stay-encrypted";
const NEW_TEXT: &str = "edited-text-that-must-stay-encrypted";

fn assert_encrypted_at_rest(server: &Server, plaintext: &str, action: &str) {
    let rows = server.stored_pastas();
    assert_eq!(rows.len(), 1, "expected the one paste after {action}");
    assert!(
        !rows[0].content.contains(plaintext),
        "after {action} the database holds the plaintext: content = '{}'",
        rows[0].content
    );
}

/// Performs one password-authorised request on a fresh paste, then checks the
/// stored row and that the password still works after a restart.
fn check_route(form: Form, password: &str, route: &str, new_text: Option<&str>) {
    let mut server = Server::start();
    let slug = server.create(&form.text("content", SECRET_TEXT));
    assert_encrypted_at_rest(&server, SECRET_TEXT, "upload");

    let mut request = Form::password(password);
    if let Some(text) = new_text {
        request = request.text("content", text);
    }
    let reply = server.post(&format!("/{route}/{slug}"), &request);
    assert!(
        reply.status < 400 && !reply.location().contains("incorrect"),
        "POST /{route} with the right password was refused: status {} location '{}'",
        reply.status,
        reply.location()
    );

    let expected = new_text.unwrap_or(SECRET_TEXT);
    let stored = server.stored_pastas();
    server.restart();
    let reopened = server.post(&format!("/upload/{slug}"), &Form::password(password));
    let opens = reopened.status == STATUS_OK && reopened.text().contains(expected);
    assert!(
        stored.len() == 1 && !stored[0].content.contains(expected) && opens,
        "after POST /{route}: plaintext in database: {}, password still opens the paste after a \
         restart: {opens} (status {} location '{}'), stored rows after the request: {stored:?}",
        stored.iter().any(|row| row.content.contains(expected)),
        reopened.status,
        reopened.location()
    );
}

#[test]
fn view_upload_keeps_private_paste_encrypted() {
    check_route(Form::private(PASSWORD), PASSWORD, "upload", None);
}

#[test]
fn view_short_link_keeps_private_paste_encrypted() {
    check_route(Form::private(PASSWORD), PASSWORD, "p", None);
}

#[test]
fn view_raw_keeps_private_paste_encrypted() {
    check_route(Form::private(PASSWORD), PASSWORD, "raw", None);
}

#[test]
fn view_raw_keeps_secret_paste_encrypted() {
    check_route(Form::secret(RANDOM_KEY), RANDOM_KEY, "raw", None);
}

#[test]
fn edit_private_form_keeps_private_paste_encrypted() {
    check_route(Form::private(PASSWORD), PASSWORD, "edit_private", None);
}

#[test]
fn submit_edit_private_stores_new_text_encrypted() {
    check_route(
        Form::private(PASSWORD),
        PASSWORD,
        "submit_edit_private",
        Some(NEW_TEXT),
    );
}

#[test]
fn legacy_edit_stores_new_text_encrypted() {
    check_route(Form::private(PASSWORD), PASSWORD, "edit", Some(NEW_TEXT));
}
