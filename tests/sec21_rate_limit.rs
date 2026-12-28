//! GHSA-vgg7: password guessing must be rate limited per client IP.

mod common;

use common::{private_paste, Form, Server};

const ADMIN_PASSWORD_ENV: &str = "MICROBIN_ADMIN_PASSWORD";
const ADMIN_PASSWORD: &str = "operator-chosen-password";
const PASTE_PASSWORD: &str = "paste-password";
const SECRET: &str = "RATE-LIMITED-SECRET";
const TOO_MANY_REQUESTS: u16 = 429;
const ALLOWED_FAILURES: usize = 10;
const GUESSES: usize = 15;
const SUCCESSFUL_REQUESTS: usize = 30;

fn start() -> Server {
    Server::start_with(&[(ADMIN_PASSWORD_ENV, ADMIN_PASSWORD)])
}

fn password_form(password: &str) -> Form {
    Form::new().text("password", password)
}

fn admin_form(password: &str) -> Form {
    Form::new().text("username", "admin").text("password", password)
}

/// Sends wrong passwords and checks that only the first ten are answered.
fn assert_guessing_is_limited(
    server: &Server,
    path: &str,
    form: fn(&str) -> Form,
    headers_for_attempt: fn(usize) -> Vec<(&'static str, String)>,
) {
    let statuses: Vec<u16> = (1..=GUESSES)
        .map(|attempt| {
            let headers = headers_for_attempt(attempt);
            let headers: Vec<(&str, &str)> =
                headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
            server
                .post_with(path, &form(&format!("wrong-guess-{attempt}")), &headers)
                .status
        })
        .collect();
    let (allowed, excess) = statuses.split_at(ALLOWED_FAILURES);
    assert!(
        !allowed.contains(&TOO_MANY_REQUESTS),
        "{path}: the first {ALLOWED_FAILURES} failures must not be limited: {statuses:?}"
    );
    assert!(
        excess.iter().all(|&s| s == TOO_MANY_REQUESTS),
        "{path}: failures after the first {ALLOWED_FAILURES} must get {TOO_MANY_REQUESTS}, \
         statuses of {GUESSES} wrong passwords: {statuses:?}"
    );
}

fn no_headers(_attempt: usize) -> Vec<(&'static str, String)> {
    Vec::new()
}

fn assert_paste_endpoint_is_limited(endpoint: &str) {
    let server = start();
    let slug = server.create(&private_paste(SECRET, PASTE_PASSWORD));
    assert_guessing_is_limited(
        &server,
        &format!("/{endpoint}/{slug}"),
        password_form,
        no_headers,
    );
}

#[test]
fn guessing_on_upload_is_limited() {
    assert_paste_endpoint_is_limited("upload");
}

#[test]
fn guessing_on_raw_is_limited() {
    assert_paste_endpoint_is_limited("raw");
}

#[test]
fn guessing_on_remove_is_limited() {
    assert_paste_endpoint_is_limited("remove");
}

#[test]
fn guessing_on_admin_is_limited() {
    assert_guessing_is_limited(&start(), "/admin", admin_form, no_headers);
}

#[test]
fn spoofed_forwarded_for_does_not_reset_the_limit() {
    let server = start();
    let slug = server.create(&private_paste(SECRET, PASTE_PASSWORD));
    assert_guessing_is_limited(&server, &format!("/upload/{slug}"), password_form, |attempt| {
        vec![("X-Forwarded-For", format!("203.0.113.{attempt}"))]
    });
}

#[test]
fn successful_password_requests_are_not_limited() {
    let server = start();
    let slug = server.create(&private_paste(SECRET, PASTE_PASSWORD));

    for request in 1..=SUCCESSFUL_REQUESTS {
        for endpoint in ["upload", "raw"] {
            let path = format!("/{endpoint}/{slug}");
            let reply = server.post(&path, &password_form(PASTE_PASSWORD));
            assert!(
                reply.status == 200 && reply.contains(SECRET),
                "correct password request {request} on {path} got status {}",
                reply.status
            );
        }
        let admin = server.post("/admin", &admin_form(ADMIN_PASSWORD));
        assert_eq!(admin.status, 200, "successful admin login {request} was rejected");
    }
}

#[test]
fn successful_removals_are_not_limited() {
    let server = start();

    for removal in 1..=SUCCESSFUL_REQUESTS {
        let slug = server.create(&private_paste(SECRET, PASTE_PASSWORD));
        let reply = server.post(&format!("/remove/{slug}"), &password_form(PASTE_PASSWORD));
        assert!(
            reply.status == 302 && reply.location().ends_with("/list"),
            "removal {removal} with the correct password got status {} location {:?}",
            reply.status,
            reply.location()
        );
    }
}
