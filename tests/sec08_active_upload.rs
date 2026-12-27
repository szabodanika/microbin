//! Issue #370: the orphan sweep run by other requests deletes the attachment
//! directory of an upload that is still being received.

mod common;

use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::{multipart_head, read_response, Form, Reply, Server};

const FILE_NAME: &str = "slow.bin";
const FILE_BYTES: usize = 64 * 1024;
const PASSWORD: &str = "sec08-password";
const UPLOAD_START_TIMEOUT: Duration = Duration::from_secs(5);
const POLL_INTERVAL: Duration = Duration::from_millis(20);

/// The attachment being written by the upload in progress, once it exists.
fn wait_for_attachment(server: &Server) -> PathBuf {
    let attachments = server.data_dir().join("attachments");
    let start = Instant::now();
    loop {
        let found = std::fs::read_dir(&attachments)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path().join(FILE_NAME))
            .find(|path| path.exists());
        if let Some(path) = found {
            return path;
        }
        assert!(
            start.elapsed() < UPLOAD_START_TIMEOUT,
            "upload never reached the disk:\n{}",
            server.log()
        );
        std::thread::sleep(POLL_INTERVAL);
    }
}

/// Uploads `form` in two halves and lets another request run in between.
fn upload_while_listing(server: &Server, form: &Form) -> Reply {
    let body = form.body();
    let (first_half, rest) = body.split_at(body.len() / 2);

    let mut upload = server.connect();
    upload
        .write_all(multipart_head("/upload", body.len()).as_bytes())
        .and_then(|()| upload.write_all(first_half))
        .expect("send first half");
    let attachment = wait_for_attachment(server);

    assert_eq!(server.get("/list").status, 200, "GET /list during upload");
    assert!(
        attachment.exists(),
        "GET /list deleted the attachment of an upload in progress: {}\nserver log:\n{}",
        attachment.display(),
        server.log()
    );

    upload.write_all(rest).expect("send second half");
    read_response(&mut upload)
        .unwrap_or_else(|error| panic!("upload got no response: {error}\n{}", server.log()))
}

fn content() -> Vec<u8> {
    (0..FILE_BYTES).map(|i| (i % 251) as u8).collect()
}

fn assert_file_intact(server: &Server, download: &Reply) {
    assert!(
        download.status == 200 && download.body == content(),
        "uploaded file is lost or damaged: status {}, {} of {FILE_BYTES} bytes\nserver log:\n{}",
        download.status,
        download.body.len(),
        server.log()
    );
}

#[test]
fn upload_in_progress_survives_the_orphan_sweep() {
    let server = Server::start();

    let reply = upload_while_listing(&server, &Form::new().file(FILE_NAME, &content()));

    assert_eq!(reply.status, 302, "upload: {}", reply.text());
    let slug = reply.location().rsplit('/').next().unwrap_or_default();
    assert_file_intact(&server, &server.get(&format!("/file/{slug}")));
}

#[test]
fn private_upload_in_progress_survives_the_orphan_sweep() {
    let server = Server::start();
    let form = Form::new()
        .text("privacy", "private")
        .text("plain_key", PASSWORD)
        .file(FILE_NAME, &content());

    let reply = upload_while_listing(&server, &form);

    assert_eq!(reply.status, 302, "upload: {}", reply.text());
    let slug = reply
        .location()
        .trim_end_matches("/success")
        .rsplit('/')
        .next()
        .unwrap_or_default();
    let download = server.post(
        &format!("/secure_file/{slug}"),
        &Form::new().text("password", PASSWORD),
    );
    assert_file_intact(&server, &download);
}
