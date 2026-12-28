//! Issue #368: a POST answered without reading its body leaves those bytes in a
//! kept-alive socket, where they swallow the next request.

mod common;

use std::io::Write;

use common::{multipart_head, read_response, Server};

/// Around the roughly 16 KiB threshold from the issue, up to the size it used.
const BODY_SIZES: &[usize] = &[8_192, 16_384, 32_768, 65_536, 200_000];
const NEXT_REQUEST: &[u8] = b"GET /guide HTTP/1.1\r\nHost: localhost\r\n\r\n";
/// `read_response` reports a silent server with this prefix.
const TIMED_OUT: &str = "no response: Resource temporarily unavailable";

#[derive(Clone, Copy, Debug)]
enum BodyTiming {
    WithHeaders,
    AfterResponse,
}

fn plain_head(path: &str, length: usize) -> String {
    format!(
        "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: text/plain\r\nContent-Length: {length}\r\n\r\n"
    )
}

/// The next request must be answered, or the connection closed so that the
/// client can tell and retry. A request that just hangs is the bug.
fn next_request_outcome(
    server: &Server,
    head: &str,
    length: usize,
    timing: BodyTiming,
) -> Result<(), String> {
    let mut stream = server.connect();
    stream
        .write_all(head.as_bytes())
        .map_err(|error| format!("sending headers: {error}"))?;
    let body = vec![b'a'; length];
    // the server may answer and close before the whole body is written
    if matches!(timing, BodyTiming::WithHeaders) {
        let _ = stream.write_all(&body);
    }
    let first = read_response(&mut stream).map_err(|error| format!("POST: {error}"))?;
    if matches!(timing, BodyTiming::AfterResponse) {
        let _ = stream.write_all(&body);
    }
    if stream.write_all(NEXT_REQUEST).is_err() {
        return Ok(()); // closed
    }
    match read_response(&mut stream) {
        Ok(second) if second.status == 200 => Ok(()),
        Ok(second) => Err(format!(
            "POST {}, next GET answered {}",
            first.status, second.status
        )),
        Err(error) if error.starts_with(TIMED_OUT) => {
            Err(format!("POST {}, next GET hangs: {error}", first.status))
        }
        Err(_) => Ok(()), // closed
    }
}

/// Runs one kind of POST over every body size and timing.
fn failures_for(server: &Server, name: &str, head: impl Fn(usize) -> String) -> Vec<String> {
    let mut failures = Vec::new();
    for &length in BODY_SIZES {
        for timing in [BodyTiming::WithHeaders, BodyTiming::AfterResponse] {
            if let Err(error) = next_request_outcome(server, &head(length), length, timing) {
                failures.push(format!("{name}, {length} B, {timing:?}: {error}"));
            }
        }
    }
    failures
}

fn assert_no_failures(server: &Server, failures: Vec<String>) {
    assert!(
        failures.is_empty(),
        "keep-alive connection left desynced:\n{}\nserver log:\n{}",
        failures.join("\n"),
        server.log()
    );
}

#[test]
fn unread_post_body_does_not_poison_the_connection() {
    let server = Server::start();
    let mut failures = Vec::new();
    for path in ["/", "/unknown/path", "/upload", "/list"] {
        failures.extend(failures_for(&server, &format!("POST {path}"), |length| {
            plain_head(path, length)
        }));
    }
    failures.extend(failures_for(&server, "multipart POST /unknown", |length| {
        multipart_head("/unknown", length)
    }));
    assert_no_failures(&server, failures);
}

#[test]
fn rejected_login_does_not_poison_the_connection() {
    let server = Server::start_with(&[
        ("MICROBIN_BASIC_AUTH_USERNAME", "user"),
        ("MICROBIN_BASIC_AUTH_PASSWORD", "password"),
    ]);
    let failures = failures_for(&server, "POST /upload without login", |length| {
        multipart_head("/upload", length)
    });
    assert_no_failures(&server, failures);
}
