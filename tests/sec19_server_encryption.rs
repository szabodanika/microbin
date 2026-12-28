//! Server-side ("Private") encryption: GHSA-pmw4 (zero IV) and GHSA-mhfx (no
//! KDF, no integrity protection), plus compatibility with data already stored.

mod common;

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use common::{Form, Reply, Server, STATUS_OK};
use magic_crypt::{new_magic_crypt, MagicCryptTrait};
use rusqlite::{params, Connection};

const AES_BLOCK: usize = 16;
const PASSWORD: &str = "correct horse";
const FILE_NAME: &str = "ledger.txt";
const TEXT: &str = "The same private text, long enough to span several cipher blocks.";
const FILE_BYTES: &[u8] = b"account=alice;amount=100;account=bob;amount=250;end-of-ledger";

fn create_private(server: &Server, content: &str) -> String {
    server.create(
        &Form::new()
            .text("privacy", "private")
            .text("plain_key", PASSWORD)
            .text("content", content)
            .file(FILE_NAME, FILE_BYTES),
    )
}

fn password_form() -> Form {
    Form::new().text("password", PASSWORD)
}

fn open_text(server: &Server, slug: &str) -> Reply {
    server.post(&format!("/upload/{slug}"), &password_form())
}

fn download_file(server: &Server, slug: &str) -> Reply {
    server.post(&format!("/secure_file/{slug}?fname={FILE_NAME}"), &password_form())
}

fn database(server: &Server) -> Connection {
    Connection::open(server.data_dir().join("database.sqlite")).expect("open database")
}

/// (id, stored content) of every paste, oldest first.
fn stored_rows(server: &Server) -> Vec<(i64, String)> {
    let connection = database(server);
    let mut statement = connection
        .prepare("SELECT id, content FROM pasta ORDER BY rowid")
        .expect("prepare");
    let rows = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("query");
    rows.map(|row| row.expect("row")).collect()
}

/// The single file stored for a paste, whatever the fix chooses to call it.
fn stored_file(server: &Server, slug: &str) -> PathBuf {
    let dir = server.data_dir().join("attachments").join(slug);
    let files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("read {dir:?}: {e}"))
        .map(|entry| entry.expect("entry").path())
        .collect();
    assert_eq!(files.len(), 1, "expected one stored file, found {files:?}");
    files[0].clone()
}

/// Decodes standard base64 so blocks are compared as bytes. Any other storage
/// format is compared as it is.
fn ciphertext_bytes(stored: &str) -> Vec<u8> {
    const ALPHABET: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut bytes = Vec::new();
    let (mut buffer, mut bits) = (0u32, 0u32);
    for c in stored.trim_end_matches('=').chars() {
        let Some(value) = ALPHABET.find(c) else {
            return stored.as_bytes().to_vec();
        };
        buffer = (buffer << 6) | value as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((buffer >> bits) as u8);
        }
    }
    bytes
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let mut group = [0u8; 4];
        group[1..1 + chunk.len()].copy_from_slice(chunk);
        let value = u32::from_be_bytes(group);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(value >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn assert_no_shared_start(first: &[u8], second: &[u8], what: &str) {
    assert!(first.len() >= AES_BLOCK, "{what} is too short to be a ciphertext: {first:02x?}");
    assert_ne!(
        first, second,
        "{what}: identical plaintext and password gave identical ciphertext"
    );
    assert_ne!(
        &first[..AES_BLOCK],
        &second[..AES_BLOCK],
        "{what}: both ciphertexts start with the same {AES_BLOCK}-byte block (fixed IV)"
    );
}

#[test]
fn identical_text_and_password_give_unrelated_ciphertext() {
    let server = Server::start();
    let slugs = [create_private(&server, TEXT), create_private(&server, TEXT)];
    let rows = stored_rows(&server);
    assert_eq!(rows.len(), 2, "rows: {rows:?}");
    for (_, content) in &rows {
        assert!(!content.contains("private text"), "stored in clear: {content}");
    }
    assert_no_shared_start(
        &ciphertext_bytes(&rows[0].1),
        &ciphertext_bytes(&rows[1].1),
        "paste content",
    );
    for slug in slugs {
        let reply = open_text(&server, &slug);
        assert!(
            reply.status == STATUS_OK && reply.text().contains(TEXT),
            "paste no longer opens with its password: {} {}",
            reply.status,
            reply.text()
        );
    }
}

#[test]
fn identical_files_and_password_give_unrelated_ciphertext() {
    let server = Server::start();
    let slugs = [create_private(&server, TEXT), create_private(&server, TEXT)];
    let [first, second] = slugs
        .clone()
        .map(|slug| std::fs::read(stored_file(&server, &slug)).expect("stored file"));
    assert_no_shared_start(&first, &second, "attached file");
    for slug in slugs {
        let reply = download_file(&server, &slug);
        assert_eq!(reply.status, STATUS_OK, "download failed: {}", reply.text());
        assert_eq!(reply.body, FILE_BYTES, "download differs from the upload");
    }
}

#[test]
fn tampered_file_ciphertext_is_rejected() {
    let server = Server::start();
    let slug = create_private(&server, TEXT);
    let path = stored_file(&server, &slug);
    let mut ciphertext = std::fs::read(&path).expect("stored file");
    // In unauthenticated CBC this garbles one block and flips the same bit in the
    // next one, while the padding at the end stays valid.
    let target = ciphertext.len() / 3;
    ciphertext[target] ^= 0x01;
    std::fs::write(&path, &ciphertext).expect("tamper");

    let reply = download_file(&server, &slug);
    assert_ne!(
        reply.status,
        STATUS_OK,
        "a modified file was decrypted and served as genuine: {:?}",
        reply.text()
    );
    assert!(server.is_alive(), "server died:\n{}", server.log());
}

#[test]
fn truncated_text_ciphertext_is_rejected() {
    const KEPT: &str = "PAY BOB 9 EUR ."; // 15 bytes, then 0x01 ends the block
    let content = format!("{KEPT}\u{1}..NO, CANCEL THAT, DO NOT PAY ANYTHING");
    let mut server = Server::start();
    let slug = create_private(&server, &content);
    let (id, stored) = stored_rows(&server).remove(0);
    // Cut everything after the first block. Without an integrity check the
    // shortened text decrypts, because its last byte looks like valid padding.
    let truncated = base64(&ciphertext_bytes(&stored)[..AES_BLOCK]);
    database(&server)
        .execute("UPDATE pasta SET content = ?1 WHERE id = ?2", params![truncated, id])
        .expect("tamper");
    server.restart();

    let reply = open_text(&server, &slug);
    let page = reply.text();
    assert!(
        !page.contains(KEPT),
        "a truncated ciphertext was decrypted and shown as the paste (status {}): {:?}",
        reply.status,
        page.lines().find(|line| line.contains(KEPT))
    );
    assert!(server.is_alive(), "server died:\n{}", server.log());
}

/// Puts a private paste on disk exactly as MicroBin 2.1.4 wrote it (magic_crypt
/// AES-256, only the old columns), then checks it still opens. This passes on
/// the unfixed build and must keep passing.
#[test]
fn private_paste_stored_by_the_old_version_still_opens() {
    const LEGACY_TEXT: &str = "written by microbin 2.1.4";
    const LEGACY_FILE: &[u8] = b"file attached with microbin 2.1.4, more than one block";
    let mut server = Server::start();
    // only used to obtain a valid id and its slug
    let slug = server.create(&Form::new().text("privacy", "public").text("content", "seed"));
    let (id, _) = stored_rows(&server).remove(0);

    let cipher = new_magic_crypt!(PASSWORD, 256);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_secs() as i64;
    let connection = database(&server);
    connection
        .execute("DELETE FROM pasta WHERE id = ?1", params![id])
        .expect("delete seed");
    connection
        .execute(
            "INSERT INTO pasta (id, content, file_name, file_size, extension, read_only,
                private, editable, encrypt_server, encrypt_client, encrypted_key, created,
                expiration, last_read, read_count, burn_after_reads, attachments, pasta_type)
             VALUES (?1, ?2, ?3, ?4, '', 0, 1, 0, 1, 0, '', ?5, 0, ?5, 0, 0, 'null', 'text')",
            params![
                id,
                cipher.encrypt_str_to_base64(LEGACY_TEXT),
                FILE_NAME,
                LEGACY_FILE.len() as i64,
                now
            ],
        )
        .expect("insert legacy row");
    drop(connection);
    let dir = server.data_dir().join("attachments").join(&slug);
    std::fs::create_dir_all(&dir).expect("attachment dir");
    std::fs::write(
        dir.join(format!("{FILE_NAME}.enc")),
        cipher.encrypt_bytes_to_bytes(LEGACY_FILE),
    )
    .expect("legacy file");
    server.restart();

    let reply = open_text(&server, &slug);
    assert!(
        reply.status == STATUS_OK && reply.text().contains(LEGACY_TEXT),
        "legacy paste no longer opens: {} {}\n{}",
        reply.status,
        reply.text(),
        server.log()
    );
    let file = download_file(&server, &slug);
    assert_eq!(file.status, STATUS_OK, "legacy file: {}\n{}", file.text(), server.log());
    assert_eq!(file.body, LEGACY_FILE, "legacy file decrypts to something else");
}
