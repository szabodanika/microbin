//! GHSA-g3pg, GHSA-mv42, GHSA-h476, GHSA-hgc4, issue #322: paste ids must be
//! unguessable and collisions must not take the server down.

mod common;

use std::collections::HashSet;

use common::{slug_to_id, Form, Server, STATUS_FOUND};
use rusqlite::{params, Connection};

const SAMPLE_SIZE: usize = 40;
/// With about 40 random bits, all 40 samples staying below 2^36 has a chance of 2^-160.
const MIN_EXPECTED_MAX_ID: u64 = 1 << 36;
const MAX_SLUG_WORDS: usize = 7;
/// Enough uploads to make a 16-bit collision practically certain (about 17 expected).
const FLOOD_UPLOADS: usize = 1500;
const LOG_TAIL_CHARS: usize = 1500;

fn text_paste(content: &str) -> Form {
    Form::new().text("content", content).text("privacy", "public")
}

#[test]
fn new_ids_come_from_a_large_space() {
    let server = Server::start();
    let slugs: Vec<String> = (0..SAMPLE_SIZE)
        .map(|i| server.create(&text_paste(&format!("sample {i}"))))
        .collect();

    for slug in &slugs {
        let words = slug.split('-').count();
        assert!(
            words <= MAX_SLUG_WORDS,
            "slug {slug:?} has {words} words, more than {MAX_SLUG_WORDS}"
        );
    }
    let ids: Vec<u64> = slugs.iter().map(|s| slug_to_id(s)).collect();
    let max = ids.iter().copied().max().expect("samples");
    assert!(
        max >= MIN_EXPECTED_MAX_ID,
        "ids are guessable: the largest of {SAMPLE_SIZE} new ids is {max} \
         ({} bits), slugs {:?}",
        u64::BITS - max.leading_zeros(),
        &slugs[..5]
    );
    assert_eq!(
        ids.iter().collect::<HashSet<_>>().len(),
        SAMPLE_SIZE,
        "new ids repeat: {ids:?}"
    );
}

fn log_tail(server: &Server) -> String {
    let log = server.log();
    let panics: Vec<&str> = log.lines().filter(|l| l.contains("panicked")).take(3).collect();
    let tail: String = log
        .chars()
        .skip(log.chars().count().saturating_sub(LOG_TAIL_CHARS))
        .collect();
    format!("first panics: {panics:#?}\nlog tail:\n{tail}")
}

#[test]
fn many_uploads_never_crash_the_server() {
    let server = Server::start();

    for upload in 1..=FLOOD_UPLOADS {
        let result = server
            .try_post("/upload", &text_paste(&format!("flood {upload}")))
            .map(|reply| reply.status);
        assert!(
            result == Ok(STATUS_FOUND),
            "upload {upload} of {FLOOD_UPLOADS} failed with {result:?}\n{}",
            log_tail(&server)
        );
    }
    assert!(
        server.is_alive(),
        "server stopped answering after {FLOOD_UPLOADS} uploads\n{}",
        log_tail(&server)
    );
}

/// Writes a paste the way an older release stored it, with a 16-bit id.
fn insert_old_paste(server: &Server, id: u64, content: &str, file_name: &str, file_size: usize) {
    let db = Connection::open(server.data_dir().join("database.sqlite")).expect("open database");
    db.execute(
        "INSERT INTO pasta (id, content, file_name, file_size, extension, read_only, private,
            editable, encrypt_server, encrypt_client, encrypted_key, created, expiration,
            last_read, read_count, burn_after_reads, pasta_type, attachments)
         VALUES (?1, ?2, ?3, ?4, '', 0, 0, 1, 0, 0, '', strftime('%s','now'), 0,
            strftime('%s','now'), 0, 0, 'text', 'null')",
        params![id, content, file_name, file_size as u64],
    )
    .expect("insert old paste");
}

#[test]
fn pastes_with_old_small_ids_still_open_at_their_old_urls() {
    const OLD_PASTES: [(u64, &str); 3] = [
        (7, "snail"),
        (12_345, "sloth-ant-lion"),
        (65_535, "spider-zebra-zebra"),
    ];
    const FILE_NAME: &str = "old.txt";
    const FILE_CONTENT: &str = "bytes of an old attachment";
    let mut server = Server::start();

    for (id, slug) in OLD_PASTES {
        let dir = server.data_dir().join("attachments").join(slug);
        std::fs::create_dir_all(&dir).expect("attachment dir");
        std::fs::write(dir.join(FILE_NAME), FILE_CONTENT).expect("attachment");
        insert_old_paste(
            &server,
            id,
            &format!("old content {id}"),
            FILE_NAME,
            FILE_CONTENT.len(),
        );
    }
    server.restart();

    for (id, slug) in OLD_PASTES {
        let page = server.get(&format!("/upload/{slug}"));
        assert!(
            page.contains(&format!("old content {id}")),
            "old paste {id} no longer opens at /upload/{slug}: status {}",
            page.status
        );
        let raw = server.get(&format!("/raw/{slug}"));
        assert_eq!(
            raw.text(),
            format!("old content {id}"),
            "old paste {id} at /raw/{slug}: status {}",
            raw.status
        );
        let file = server.get(&format!("/file/{slug}"));
        assert_eq!(
            file.text(),
            FILE_CONTENT,
            "old attachment of paste {id} at /file/{slug}: status {}",
            file.status
        );
    }
}
