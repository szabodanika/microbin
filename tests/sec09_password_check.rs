//! Wrong or empty passwords must never view, edit, overwrite or delete a
//! protected paste (GHSA f49f, 8fp7, 34m8, rf9j, j7xj, j592, 6q39), while the
//! right password keeps working.

mod common;

use common::{Form, Reply, Server, STATUS_FOUND, STATUS_OK};

const PASSWORD: &str = "owner-password";
const RANDOM_KEY: &str = "k3y0fth3s3cr3tpa";
/// The operator's administrator password, allowed to delete read-only pastes.
const ADMIN_PASSWORD: &str = "operator-chosen-password";
const WRONG_PASSWORDS: [Option<&str>; 3] = [Some("wrong-password"), Some(""), None];
const SECRET_TEXT: &str = "original-secret-text";
const REPLACEMENT: &str = "attacker-replacement-text";
const FILE_NAME: &str = "confidential-report.txt";
const FILE_BYTES: &[u8] = b"confidential file bytes";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    PrivateText,
    PrivateFileOnly,
    /// A private text paste whose owner saved it with empty content.
    PrivateEmptied,
    Secret,
    ReadOnly,
    ReadOnlyWithoutPassword,
}

impl Kind {
    fn form(self) -> Form {
        match self {
            Kind::PrivateText | Kind::PrivateEmptied => {
                Form::private(PASSWORD).text("content", SECRET_TEXT)
            }
            Kind::PrivateFileOnly => Form::private(PASSWORD).file(FILE_NAME, FILE_BYTES),
            Kind::Secret => Form::secret(RANDOM_KEY).text("content", SECRET_TEXT),
            Kind::ReadOnly => Form::new()
                .text("privacy", "readonly")
                .text("plain_key", PASSWORD)
                .text("content", SECRET_TEXT),
            Kind::ReadOnlyWithoutPassword => Form::new()
                .text("privacy", "readonly")
                .text("content", SECRET_TEXT),
        }
    }

    fn password(self) -> &'static str {
        match self {
            Kind::Secret => RANDOM_KEY,
            _ => PASSWORD,
        }
    }

    fn create(self, server: &Server) -> String {
        let slug = server.create(&self.form());
        if self == Kind::PrivateEmptied {
            let reply = server.post(
                &format!("/submit_edit_private/{slug}"),
                &Form::password(PASSWORD).text("content", ""),
            );
            assert_eq!(
                reply.status,
                STATUS_FOUND,
                "owner could not save empty content: {}",
                reply.text()
            );
        }
        slug
    }
}

fn password_form(password: Option<&str>) -> Form {
    match password {
        Some(password) => Form::password(password),
        None => Form::new(),
    }
}

fn describe(reply: &Reply) -> String {
    format!(
        "status {} location '{}' body {} bytes",
        reply.status,
        reply.location(),
        reply.body.len()
    )
}

/// Sends every wrong password to the view routes and reports each response that
/// gave something away.
fn view_leaks(kind: Kind) -> Vec<String> {
    let server = Server::start();
    let slug = kind.create(&server);
    let mut violations = Vec::new();
    for route in ["upload", "p", "raw", "edit_private", "secure_file"] {
        for wrong in WRONG_PASSWORDS {
            let reply = server.post(&format!("/{route}/{slug}"), &password_form(wrong));
            let body = reply.text();
            let shows_paste = reply.status == STATUS_OK
                && [
                    SECRET_TEXT,
                    FILE_NAME,
                    "confidential file bytes",
                    "<textarea",
                ]
                .iter()
                .any(|leak| body.contains(leak));
            // an emptied paste has nothing to show, yet must not be "opened"
            let opened_empty_paste = kind == Kind::PrivateEmptied
                && reply.status == STATUS_OK
                && (body.contains("<textarea")
                    || body.contains("id=\"copy-url-button\"")
                    || body.contains(&format!("/remove/{slug}")));
            if shows_paste || opened_empty_paste {
                violations.push(format!(
                    "{kind:?}: POST /{route} with password {wrong:?} opened the paste: {}",
                    describe(&reply)
                ));
            }
        }
    }
    violations
}

/// Runs each modifying route with each wrong password against a fresh paste and
/// reports every attack that changed the stored paste or claimed success.
fn modification_violations(kind: Kind) -> Vec<String> {
    let server = Server::start();
    let mut violations = Vec::new();
    for route in ["edit", "submit_edit_private", "remove"] {
        for wrong in WRONG_PASSWORDS {
            let slug = kind.create(&server);
            let rows = server.stored_pastas();
            let files = server.attachments();
            let form = password_form(wrong).text("content", REPLACEMENT);
            let reply = server.post(&format!("/{route}/{slug}"), &form);

            let rows_changed = server.stored_pastas() != rows;
            let files_changed = server.attachments() != files;
            let success_redirect = reply.status == STATUS_FOUND
                && !reply.location().contains("incorrect")
                && !reply.location().contains("/auth_");
            // read-only pastes are public: what visitors see must not change either,
            // even if the change only happened in the server's memory
            let served_changed = matches!(kind, Kind::ReadOnly | Kind::ReadOnlyWithoutPassword)
                && server.get(&format!("/raw/{slug}")).text() != SECRET_TEXT;
            if rows_changed || files_changed || served_changed || success_redirect {
                violations.push(format!(
                    "{kind:?}: POST /{route} with password {wrong:?}: database changed: \
                     {rows_changed}, files changed: {files_changed}, served content changed: \
                     {served_changed}, {}",
                    describe(&reply)
                ));
            }
        }
    }
    violations
}

fn assert_no_violations(violations: Vec<String>) {
    assert!(
        violations.is_empty(),
        "{} password checks were bypassed:\n{}",
        violations.len(),
        violations.join("\n")
    );
}

fn assert_shows(reply: &Reply, expected: &str, action: &str) {
    assert!(
        reply.status == STATUS_OK && reply.text().contains(expected),
        "{action} with the right password must show '{expected}', got {}:\n{}",
        describe(reply),
        reply.text()
    );
}

fn assert_owner_can_delete(server: &Server, slug: &str, password: &str) {
    let reply = server.post(&format!("/remove/{slug}"), &Form::password(password));
    assert!(
        reply.status == STATUS_FOUND && reply.location().ends_with("/list"),
        "delete with the right password failed: {}",
        describe(&reply)
    );
    assert!(
        server.stored_pastas().is_empty(),
        "paste {slug} still stored after the owner deleted it"
    );
}

#[test]
fn private_text_paste_rejects_wrong_passwords() {
    let mut violations = view_leaks(Kind::PrivateText);
    violations.extend(modification_violations(Kind::PrivateText));
    assert_no_violations(violations);
}

#[test]
fn private_file_only_paste_rejects_wrong_passwords() {
    let mut violations = view_leaks(Kind::PrivateFileOnly);
    violations.extend(modification_violations(Kind::PrivateFileOnly));
    assert_no_violations(violations);
}

#[test]
fn private_paste_saved_empty_rejects_wrong_passwords() {
    let mut violations = view_leaks(Kind::PrivateEmptied);
    violations.extend(modification_violations(Kind::PrivateEmptied));
    assert_no_violations(violations);
}

#[test]
fn secret_paste_rejects_wrong_passwords() {
    let mut violations = view_leaks(Kind::Secret);
    violations.extend(modification_violations(Kind::Secret));
    assert_no_violations(violations);
}

#[test]
fn readonly_paste_rejects_wrong_passwords() {
    assert_no_violations(modification_violations(Kind::ReadOnly));
}

#[test]
fn readonly_paste_without_password_cannot_be_changed() {
    assert_no_violations(modification_violations(Kind::ReadOnlyWithoutPassword));
}

#[test]
fn private_text_owner_can_view_edit_and_delete() {
    let server = Server::start();
    let slug = Kind::PrivateText.create(&server);
    for route in ["upload", "p", "raw", "edit_private"] {
        let reply = server.post(&format!("/{route}/{slug}"), &Form::password(PASSWORD));
        assert_shows(&reply, SECRET_TEXT, &format!("POST /{route}"));
    }
    for (route, new_text) in [("submit_edit_private", "second"), ("edit", "third")] {
        let slug = Kind::PrivateText.create(&server);
        let reply = server.post(
            &format!("/{route}/{slug}"),
            &Form::password(PASSWORD).text("content", new_text),
        );
        assert!(
            reply.status == STATUS_FOUND && !reply.location().contains("incorrect"),
            "POST /{route} with the right password was refused: {}",
            describe(&reply)
        );
        let view = server.post(&format!("/raw/{slug}"), &Form::password(PASSWORD));
        assert!(
            view.status == STATUS_OK && view.text() == new_text,
            "after POST /{route} the password must open the new text '{new_text}', got {}: {}",
            describe(&view),
            view.text()
        );
    }
    let server = Server::start();
    let slug = Kind::PrivateText.create(&server);
    assert_owner_can_delete(&server, &slug, PASSWORD);
}

#[test]
fn file_only_and_emptied_owner_can_view_and_delete() {
    for kind in [Kind::PrivateFileOnly, Kind::PrivateEmptied] {
        let server = Server::start();
        let slug = kind.create(&server);
        let view = server.post(&format!("/upload/{slug}"), &Form::password(PASSWORD));
        assert_shows(&view, &slug, &format!("{kind:?} POST /upload"));
        if kind == Kind::PrivateFileOnly {
            assert_shows(&view, FILE_NAME, "file-only POST /upload");
            let file = server.post(&format!("/secure_file/{slug}"), &Form::password(PASSWORD));
            assert!(
                file.status == STATUS_OK && file.body == FILE_BYTES,
                "right password must download the file, got {}",
                describe(&file)
            );
        }
        assert_owner_can_delete(&server, &slug, PASSWORD);
    }
}

#[test]
fn secret_owner_can_view_and_delete() {
    let server = Server::start();
    let slug = Kind::Secret.create(&server);
    for route in ["upload", "p", "raw"] {
        let reply = server.post(&format!("/{route}/{slug}"), &Form::password(RANDOM_KEY));
        assert_shows(&reply, SECRET_TEXT, &format!("secret POST /{route}"));
    }
    assert_owner_can_delete(&server, &slug, Kind::Secret.password());
}

#[test]
fn readonly_owner_can_edit_and_delete() {
    let server = Server::start();
    let slug = Kind::ReadOnly.create(&server);
    let reply = server.post(
        &format!("/edit/{slug}"),
        &Form::password(PASSWORD).text("content", "owner-edit"),
    );
    assert!(
        reply.status == STATUS_FOUND && !reply.location().contains("incorrect"),
        "read-only edit with the right password was refused: {}",
        describe(&reply)
    );
    let view = server.get(&format!("/raw/{slug}"));
    assert!(
        view.text() == "owner-edit",
        "read-only paste must show the owner's edit, got: {}",
        view.text()
    );
    assert_owner_can_delete(&server, &slug, PASSWORD);
}

#[test]
fn admin_password_can_delete_readonly_paste_without_password() {
    let server = Server::start_with(&[("MICROBIN_ADMIN_PASSWORD", ADMIN_PASSWORD)]);
    let slug = Kind::ReadOnlyWithoutPassword.create(&server);
    assert_owner_can_delete(&server, &slug, ADMIN_PASSWORD);
}
