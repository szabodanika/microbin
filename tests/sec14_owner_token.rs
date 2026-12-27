//! GHSA-h8ph, issue #323: the `owner_token` cookie must not be forgeable.

mod common;

use std::time::{SystemTime, UNIX_EPOCH};

use common::{slug_to_id, Form, Server};
use harsh::Harsh;

const SECRET: &str = "OWNER-TOKEN-SECRET-TEXT";
const HASHIDS_MIN_LENGTH: usize = 6;
const FORGED_LIFETIME_SECS: u64 = 86_400;

fn burn_once_paste() -> Form {
    Form::new()
        .text("content", SECRET)
        .text("privacy", "public")
        .text("burn_after", "1")
}

/// The cookie anyone can compute: Hashids with an empty salt of [expiry, id].
fn forged_cookie(slug: &str) -> String {
    let expiry = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_secs()
        + FORGED_LIFETIME_SECS;
    let token = Harsh::builder()
        .length(HASHIDS_MIN_LENGTH)
        .build()
        .expect("hashids")
        .encode(&[expiry, slug_to_id(slug)]);
    format!("owner_token={token}")
}

#[test]
fn forged_owner_token_does_not_skip_the_read_count() {
    let server = Server::start();
    let slug = server.create(&burn_once_paste());
    let cookie = forged_cookie(&slug);
    let path = format!("/upload/{slug}");

    let first = server.get_with(&path, &[("Cookie", &cookie)]);
    assert!(
        first.contains(SECRET),
        "the single allowed read should work: status {}",
        first.status
    );

    let second = server.get_with(&path, &[("Cookie", &cookie)]);
    assert!(
        !second.contains(SECRET),
        "burn-after-1 paste was shown twice to a client with a forged cookie {cookie:?}: \
         the forged token suppressed the read count"
    );
    let raw = server.get(&format!("/raw/{slug}"));
    assert!(
        !raw.contains(SECRET),
        "after forged-cookie reads the paste is still readable at /raw (status {})",
        raw.status
    );
}

#[test]
fn real_creator_cookie_still_skips_the_read_count() {
    let server = Server::start();
    let created = server.post("/upload", &burn_once_paste());
    assert_eq!(created.status, 302, "upload failed: {}", created.text());
    let slug = created.location().rsplit('/').next().expect("slug").to_string();
    let cookie = created.cookies();
    assert!(!cookie.is_empty(), "creating a paste must issue the owner cookie");
    let path = format!("/upload/{slug}");

    let own = server.get_with(&path, &[("Cookie", &cookie)]);
    assert!(
        own.contains(SECRET),
        "creator view with {cookie:?} failed: status {}",
        own.status
    );

    let recipient = server.get(&path);
    assert!(
        recipient.contains(SECRET),
        "the creator's own view used up the single read; recipient got status {}",
        recipient.status
    );
    assert!(
        !server.get(&path).contains(SECRET),
        "burn-after-1 paste still readable after the recipient read it"
    );
}
