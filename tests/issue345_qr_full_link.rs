mod common;

use common::{Form, Server, STATUS_OK};
use qrcode_generator::QrCodeEcc;

const PUBLIC_PATH_ENV: &str = "MICROBIN_PUBLIC_PATH";
const SHORT_PATH_ENV: &str = "MICROBIN_SHORT_PATH";
const QR_ENV: &str = "MICROBIN_QR";
const ENABLED: &str = "true";
const PUBLIC_PATH: &str = "https://paste.example.com";
const SHORT_PATH: &str = "https://p.example.com";
const UNSET_SHORT_PATHS: [Option<&str>; 3] = [None, Some(""), Some("/")];
const QR_SIZE: usize = 256;

fn assert_qr_links(short_path: Option<&str>, content: &str, expected_prefix: &str) {
    let mut env = vec![(PUBLIC_PATH_ENV, PUBLIC_PATH), (QR_ENV, ENABLED)];
    env.extend(short_path.map(|value| (SHORT_PATH_ENV, value)));
    let server = Server::start_with(&env);
    let slug = server.create(
        &Form::new()
            .text("content", content)
            .text("privacy", "public"),
    );
    let expected = format!("{expected_prefix}/{slug}");
    let svg = qrcode_generator::to_svg_to_string(&expected, QrCodeEcc::Low, QR_SIZE, None::<&str>)
        .expect("qr svg");

    let reply = server.get(&format!("/qr/{slug}"));

    assert_eq!(reply.status, STATUS_OK);
    assert!(
        reply.contains(&svg),
        "QR code does not hold {expected} with short path {short_path:?}"
    );
}

#[test]
fn empty_short_path_keeps_the_public_path_in_the_qr_code() {
    for short_path in UNSET_SHORT_PATHS {
        assert_qr_links(short_path, "some text", &format!("{PUBLIC_PATH}/upload"));
        assert_qr_links(
            short_path,
            "https://example.org/",
            &format!("{PUBLIC_PATH}/url"),
        );
    }
}

#[test]
fn short_path_takes_precedence_in_the_qr_code() {
    assert_qr_links(Some(SHORT_PATH), "some text", &format!("{SHORT_PATH}/p"));
    assert_qr_links(
        Some(SHORT_PATH),
        "https://example.org/",
        &format!("{SHORT_PATH}/u"),
    );
}
