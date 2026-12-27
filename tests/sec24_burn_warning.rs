//! Issue #339: with MICROBIN_WARN_BEFORE_BURN on, only pressing "Show content"
//! uses up the last read, so a link preview cannot burn a paste.

mod common;

use common::{private_paste, Form, Reply, Server, STATUS_OK};

const WARN: (&str, &str) = ("MICROBIN_WARN_BEFORE_BURN", "true");
const WARNING: &str = "This will be deleted once you view it";
const SECRET: &str = "BURN-WARNING-SECRET";
const FILE_NAME: &str = "note.bin";
const FILE_BYTES: &[u8] = b"burn warning file";
const BOT_VISITS: usize = 5;

fn burn_once() -> Form {
    Form::new()
        .text("content", SECRET)
        .text("privacy", "public")
        .text("burn_after", "1")
}

/// What pressing "Show content" sends.
fn show_content(server: &Server, path: &str) -> Reply {
    server.post(path, &Form::new().text("password", ""))
}

fn assert_warning_only(reply: &Reply, path: &str) {
    assert_eq!(reply.status, STATUS_OK, "{path}");
    assert!(reply.contains(WARNING), "{path}: no warning: {}", reply.text());
    assert!(!reply.contains(SECRET), "{path}: content shown with the warning");
}

#[test]
fn without_the_setting_opening_the_link_shows_the_content_at_once() {
    let server = Server::start();
    let slug = server.create(&burn_once());

    let reply = server.get(&format!("/upload/{slug}"));

    assert!(reply.contains(SECRET) && !reply.contains(WARNING), "{}", reply.text());
}

#[test]
fn visits_do_not_burn_until_the_button_is_pressed() {
    for route in ["upload", "p"] {
        let server = Server::start_with(&[WARN]);
        let path = format!("/{route}/{}", server.create(&burn_once()));

        for _ in 0..BOT_VISITS {
            assert_warning_only(&server.get(&path), &path);
        }
        let shown = show_content(&server, &path);
        assert!(shown.contains(SECRET), "{path}: {} {}", shown.status, shown.text());
        let again = show_content(&server, &path);
        assert!(!again.contains(SECRET), "{path}: shown twice");
    }
}

#[test]
fn files_can_be_downloaded_after_showing_the_content() {
    let server = Server::start_with(&[WARN]);
    let slug = server.create(&burn_once().file(FILE_NAME, FILE_BYTES));

    let shown = show_content(&server, &format!("/upload/{slug}"));
    let file = server.get_with(&format!("/file/{slug}"), &[("Cookie", &shown.cookies())]);

    assert_eq!((file.status, file.body.as_slice()), (STATUS_OK, FILE_BYTES));
}

#[test]
fn earlier_reads_of_a_longer_lived_paste_are_not_interrupted() {
    let server = Server::start_with(&[WARN]);
    let slug = server.create(&Form::new().text("content", SECRET).text("burn_after", "10"));
    let path = format!("/upload/{slug}");

    for read in 1..10 {
        assert!(server.get(&path).contains(SECRET), "read {read} was interrupted");
    }
    assert_warning_only(&server.get(&path), &path);
}

#[test]
fn the_uploader_sees_their_own_paste_without_a_warning() {
    let server = Server::start_with(&[WARN]);
    let created = server.post("/upload", &burn_once());
    let path = created.location().to_string();
    let path = &path[path.find("/upload/").expect("redirect to the paste")..];

    let reply = server.get_with(path, &[("Cookie", &created.cookies())]);

    assert!(reply.contains(SECRET) && !reply.contains(WARNING), "{}", reply.text());
    assert_warning_only(&server.get(path), path);
}

#[test]
fn password_protected_pastes_keep_their_password_step_only() {
    let server = Server::start_with(&[WARN]);
    let form = private_paste(SECRET, "pw").text("burn_after", "1");
    let path = format!("/upload/{}", server.create(&form));

    let shown = server.post(&path, &Form::new().text("password", "pw"));

    assert!(shown.contains(SECRET), "{} {}", shown.status, shown.text());
}
