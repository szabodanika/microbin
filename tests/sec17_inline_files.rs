//! Uploaded files served inline as active content through
//! `GET /file/{id}?preview=true`. GHSA-gjxv, 5vg3, jrww and MICR-2026-001-B.

mod common;

use common::{Form, Reply, Server};

const STATUS_OK: u16 = 200;
const DISPOSITION: &str = "content-disposition";
const CONTENT_TYPE: &str = "content-type";
const SNIFF_HEADER: &str = "x-content-type-options";
const NO_SNIFF: &str = "nosniff";

const SCRIPT_PAYLOAD: &[u8] =
    b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(document.domain)</script></svg>";

const ACTIVE_FILES: [&str; 8] = [
    "evil.html",
    "evil.htm",
    "evil.svg",
    "EVIL.SVG",
    "evil.xhtml",
    "evil.xml",
    "evil.js",
    "evil.mjs",
];

const PNG_HEADER: &[u8] = b"\x89PNG\r\n\x1a\n";

/// Smallest valid file headers are enough: the server picks the type by name.
const PREVIEWABLE: [(&str, &str, &[u8]); 7] = [
    ("paper.pdf", "application/pdf", b"%PDF-1.4"),
    ("clip.mp4", "video/mp4", b"\x00\x00\x00\x18ftypmp42"),
    ("song.mp3", "audio/mpeg", b"ID3\x04\x00"),
    ("pixel.png", "image/png", PNG_HEADER),
    ("pixel.jpg", "image/jpeg", b"\xff\xd8\xff\xe0\x00\x10JFIF\x00"),
    ("pixel.gif", "image/gif", b"GIF89a\x01\x00\x01\x00"),
    ("pixel.webp", "image/webp", b"RIFF\x1a\x00\x00\x00WEBPVP8 "),
];

fn describe(reply: &Reply) -> String {
    format!(
        "status={} content-type={:?} content-disposition={:?} x-content-type-options={:?}",
        reply.status,
        reply.header(CONTENT_TYPE),
        reply.header(DISPOSITION),
        reply.header(SNIFF_HEADER)
    )
}

/// None if the browser would save the file instead of running it.
fn inline_risk(label: &str, reply: &Reply) -> Option<String> {
    let safe = reply.status == STATUS_OK
        && reply.header(DISPOSITION).starts_with("attachment")
        && reply.header(SNIFF_HEADER) == NO_SNIFF;
    (!safe).then(|| format!("{label}: {}", describe(reply)))
}

#[test]
fn active_content_preview_is_a_download_with_nosniff() {
    let server = Server::start();
    let unsafe_replies: Vec<String> = ACTIVE_FILES
        .iter()
        .filter_map(|name| {
            let slug = server.create(
                &Form::new()
                    .text("privacy", "public")
                    .file(name, SCRIPT_PAYLOAD),
            );
            inline_risk(name, &server.get(&format!("/file/{slug}?preview=true")))
        })
        .collect();
    assert!(
        unsafe_replies.is_empty(),
        "stored XSS, these uploads run in the MicroBin origin:\n{}",
        unsafe_replies.join("\n")
    );
}

#[test]
fn active_content_attachment_preview_by_name_is_a_download_with_nosniff() {
    let server = Server::start();
    let slug = server.create(
        &Form::new()
            .text("privacy", "public")
            .file("cover.png", PNG_HEADER)
            .file("evil.svg", SCRIPT_PAYLOAD),
    );
    // the link the gallery thumbnail itself points at
    let reply = server.get(&format!("/file/{slug}?fname=evil%2Esvg&preview=true"));
    assert_eq!(
        inline_risk("attachment evil.svg", &reply),
        None,
        "stored XSS through the gallery thumbnail link"
    );
}

#[test]
fn images_and_media_still_preview_inline() {
    let server = Server::start();
    for (name, mime, bytes) in PREVIEWABLE {
        let slug = server.create(&Form::new().text("privacy", "public").file(name, bytes));
        let reply = server.get(&format!("/file/{slug}?preview=true"));
        assert_eq!(reply.status, STATUS_OK, "{name}: {}", describe(&reply));
        assert_eq!(reply.header(CONTENT_TYPE), mime, "{name}: {}", describe(&reply));
        assert!(
            reply.header(DISPOSITION).starts_with("inline"),
            "{name} no longer previews inline: {}",
            describe(&reply)
        );
        assert_eq!(reply.body, bytes, "{name}: bytes changed");
    }
}
