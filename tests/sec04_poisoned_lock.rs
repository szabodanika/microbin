//! A panic while the paste lock is held poisons it and takes down every page.
//! Padded slugs (`ant` is the digit zero) reach such a panic, and also resolve to
//! a paste although they are not its address.

mod common;

use common::{Form, Reply, Server};

const MARKER: &str = "sec04-marker";
const MARKER_URL: &str = "https://example.com/sec04-marker";
/// Longer than any QR code can hold.
const QR_OVERFLOW_PADDING: usize = 1000;
/// `eel` followed by this many `ant`s is 64^11 = 2^66: it overflows the u64 id,
/// panicking in a debug build and wrapping to zero in a release build.
const U64_OVERFLOW_PADDING: usize = 10;
/// Canonical, but larger than any id the server hands out.
const MISSING_SLUG: &str = "eel-ant-ant-ant";

const READ_ROUTES: &[&str] = &["/upload/", "/p/", "/raw/", "/qr/", "/edit/", "/auth/"];
const URL_ROUTES: &[&str] = &["/url/", "/u/"];
const FILE_ROUTES: &[&str] = &["/file/", "/archive/"];

fn leading_zeros(slug: &str) -> String {
    format!("{}{slug}", "ant-".repeat(QR_OVERFLOW_PADDING))
}

fn overflowing(slug: &str) -> String {
    format!("eel-{}{slug}", "ant-".repeat(U64_OVERFLOW_PADDING))
}

fn describe(reply: &Result<Reply, String>) -> String {
    match reply {
        Ok(reply) => format!(
            "status {}, {} bytes, location {:?}",
            reply.status,
            reply.body.len(),
            reply.location()
        ),
        Err(error) => format!("connection dropped ({error})"),
    }
}

/// Every route must answer a padded slug exactly as it answers a missing paste.
fn assert_not_found(server: &Server, routes: &[&str], slug: &str) {
    let mut failures = Vec::new();
    for route in routes {
        let missing = server.get(&format!("{route}{MISSING_SLUG}"));
        for (kind, padded) in [
            ("ant- x 1000", leading_zeros(slug)),
            ("u64 overflow", overflowing(slug)),
        ] {
            let reply = server.try_get(&format!("{route}{padded}"));
            let same = reply.as_ref().is_ok_and(|r| {
                r.status == missing.status
                    && r.body == missing.body
                    && r.location() == missing.location()
            });
            if !same {
                failures.push(format!(
                    "{route}<{kind}>: {} (missing paste: status {})",
                    describe(&reply),
                    missing.status
                ));
            }
            let list = server.try_get("/list");
            if !list.as_ref().is_ok_and(|r| r.status == 200) {
                failures.push(format!(
                    "server dead after {route}<{kind}>: /list {}",
                    describe(&list)
                ));
                panic!("{}\nserver log:\n{}", failures.join("\n"), server.log());
            }
        }
    }
    assert!(
        failures.is_empty(),
        "padded slugs were not treated as missing:\n{}",
        failures.join("\n")
    );
}

#[test]
fn qr_with_padded_slug_does_not_kill_the_server() {
    let server = Server::start();
    let slug = server.create(&Form::new().text("content", MARKER));

    let reply = server.try_get(&format!("/qr/{}", leading_zeros(&slug)));

    let list = server.try_get("/list");
    assert!(
        list.as_ref().is_ok_and(|r| r.status == 200),
        "after GET /qr/<ant- x 1000>{slug} ({}), GET /list: {}\nserver log:\n{}",
        describe(&reply),
        describe(&list),
        server.log()
    );
    assert!(reply.is_ok(), "{}\n{}", describe(&reply), server.log());
}

#[test]
fn padded_slugs_do_not_resolve_on_read_routes() {
    let server = Server::start();
    let slug = server.create(&Form::new().text("content", MARKER));
    assert_not_found(&server, READ_ROUTES, &slug);
}

#[test]
fn padded_slugs_do_not_resolve_on_url_routes() {
    let server = Server::start();
    let slug = server.create(&Form::new().text("content", MARKER_URL));
    assert_not_found(&server, URL_ROUTES, &slug);
}

#[test]
fn padded_slugs_do_not_resolve_on_file_routes() {
    let server = Server::start();
    let slug = server.create(&Form::new().file("sec04.txt", MARKER.as_bytes()));
    assert_not_found(&server, FILE_ROUTES, &slug);
}

#[test]
fn padded_slug_cannot_remove_a_paste() {
    let server = Server::start();
    let slug = server.create(&Form::new().text("content", MARKER));

    for padded in [leading_zeros(&slug), overflowing(&slug)] {
        let reply = server.try_get(&format!("/remove/{padded}"));
        let raw = server.try_get(&format!("/raw/{slug}"));
        assert!(
            raw.as_ref().is_ok_and(|r| r.text() == MARKER),
            "GET /remove/<padded>{slug} ({}) affected the paste: /raw/{slug} {}\nserver log:\n{}",
            describe(&reply),
            describe(&raw),
            server.log()
        );
    }
}
