//! GHSA-qw72: without an admin password of the operator's own there is no admin.

mod common;

use common::{private_paste, Form, Reply, Server};

const ADMIN_USERNAME: &str = "admin";
const ADMIN_PASSWORD_ENV: &str = "MICROBIN_ADMIN_PASSWORD";
const SHIPPED_PASSWORD: &str = "m1cr0b1n";
const CUSTOM_PASSWORD: &str = "operator-chosen-password";
const PASTE_PASSWORD: &str = "paste-password";
const SECRET: &str = "PRIVATE-PASTE-SECRET";

fn admin_login(server: &Server, password: &str) -> Reply {
    server.post(
        "/admin",
        &Form::new()
            .text("username", ADMIN_USERNAME)
            .text("password", password),
    )
}

fn paste_exists(server: &Server, slug: &str) -> bool {
    server
        .post(
            &format!("/upload/{slug}"),
            &Form::new().text("password", PASTE_PASSWORD),
        )
        .contains(SECRET)
}

fn assert_admin_is_disabled(env: &[(&str, &str)]) {
    let server = Server::start_with(env);
    let slug = server.create(&private_paste(SECRET, PASTE_PASSWORD));

    for password in [SHIPPED_PASSWORD, ""] {
        let reply = admin_login(&server, password);
        assert!(
            !reply.contains(&slug),
            "env {env:?}: admin login with password {password:?} listed the paste {slug} \
             (status {})",
            reply.status
        );

        let removal = server.post(
            &format!("/remove/{slug}"),
            &Form::new().text("password", password),
        );
        assert!(
            paste_exists(&server, &slug),
            "env {env:?}: password {password:?} deleted a private paste it does not protect \
             (status {}, location {:?})",
            removal.status,
            removal.location()
        );
    }
}

#[test]
fn unset_admin_password_disables_admin() {
    assert_admin_is_disabled(&[]);
}

#[test]
fn empty_admin_password_disables_admin() {
    assert_admin_is_disabled(&[(ADMIN_PASSWORD_ENV, "")]);
}

#[test]
fn shipped_admin_password_disables_admin() {
    assert_admin_is_disabled(&[(ADMIN_PASSWORD_ENV, SHIPPED_PASSWORD)]);
}

#[test]
fn custom_admin_password_logs_in_and_deletes_private_pastes() {
    let server = Server::start_with(&[(ADMIN_PASSWORD_ENV, CUSTOM_PASSWORD)]);
    let slug = server.create(&private_paste(SECRET, PASTE_PASSWORD));

    let reply = admin_login(&server, CUSTOM_PASSWORD);
    assert!(
        reply.status == 200 && reply.contains(&slug),
        "custom admin password should list the paste {slug}: status {}",
        reply.status
    );

    let removal = server.post(
        &format!("/remove/{slug}"),
        &Form::new().text("password", CUSTOM_PASSWORD),
    );
    assert!(
        !paste_exists(&server, &slug),
        "custom admin password should delete the paste: status {}, location {:?}",
        removal.status,
        removal.location()
    );
}
