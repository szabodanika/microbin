//! GHSA-mv3v: a handler that waits for the request body while holding the paste
//! lock lets one stalled client freeze the whole server.

mod common;

use std::io::Write;
use std::time::Duration;

use common::{multipart_head, Server, REQUEST_TIMEOUT};

const PROMISED_BODY_BYTES: usize = 1000;
/// Time for the server to read the headers and enter the handler.
const HANDLER_ENTRY_DELAY: Duration = Duration::from_millis(500);

fn assert_stalled_client_does_not_block(path: &str) {
    let server = Server::start();
    assert!(server.is_alive(), "server not healthy before the attack");

    let mut stalled = server.connect();
    stalled
        .write_all(multipart_head(path, PROMISED_BODY_BYTES).as_bytes())
        .expect("send headers");
    std::thread::sleep(HANDLER_ENTRY_DELAY);

    let list = server.try_get("/list");

    assert!(
        list.as_ref().is_ok_and(|r| r.status == 200),
        "one client that sent only the headers of POST {path} blocks GET /list \
         (limit {REQUEST_TIMEOUT:?}): {:?}\nserver log:\n{}",
        list.map(|r| r.status),
        server.log()
    );
    drop(stalled);
}

#[test]
fn stalled_secure_file_body_does_not_block_others() {
    assert_stalled_client_does_not_block("/secure_file/eel");
}

#[test]
fn stalled_remove_body_does_not_block_others() {
    assert_stalled_client_does_not_block("/remove/eel");
}

/// `/admin` reads its form before locking; this guards that it stays that way.
#[test]
fn stalled_admin_body_does_not_block_others() {
    assert_stalled_client_does_not_block("/admin");
}
