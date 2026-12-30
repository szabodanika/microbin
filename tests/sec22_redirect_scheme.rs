//! GHSA-46cr: the URL shortener may only redirect to http and https.

mod common;

use common::{Form, Server};

const REDIRECT_ROUTES: [&str; 2] = ["url", "u"];

const FORBIDDEN_TARGETS: [&str; 9] = [
    "javascript://example.com/%0aalert(document.domain)",
    "JavaScript://example.com/%0aalert(1)",
    "javascript:alert(1)",
    "data://text/html;base64,PHNjcmlwdD5hbGVydCgxKTwvc2NyaXB0Pg==",
    "data:text/html,hello",
    "ftp://example.com/payload.exe",
    "file://localhost/etc/passwd",
    "vbscript://example.com/payload",
    "intent://example.com/#Intent;scheme=market;end",
];

const WEB_TARGETS: [&str; 3] = [
    "http://example.com/page",
    "https://example.com/page?q=1#part",
    "HTTPS://example.com/upper-case-scheme",
];

fn url_paste(target: &str) -> Form {
    Form::new().text("content", target).text("privacy", "public")
}

fn is_web(location: &str) -> bool {
    let lower = location.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

#[test]
fn redirects_never_leave_http_and_https() {
    let server = Server::start();
    let mut offenders = Vec::new();

    for target in FORBIDDEN_TARGETS {
        let slug = server.create(&url_paste(target));
        for route in REDIRECT_ROUTES {
            let reply = server.get(&format!("/{route}/{slug}"));
            let location = reply.location();
            if !location.is_empty() && !is_web(location) {
                offenders.push(format!("/{route}: {} -> Location: {location}", reply.status));
            }
        }
    }

    assert!(
        offenders.is_empty(),
        "the shortener redirected to non-web schemes:\n{}",
        offenders.join("\n")
    );
}

#[test]
fn http_and_https_links_still_redirect() {
    let server = Server::start();

    for target in WEB_TARGETS {
        let slug = server.create(&url_paste(target));
        for route in REDIRECT_ROUTES {
            let reply = server.get(&format!("/{route}/{slug}"));
            assert_eq!(
                (reply.status, reply.location()),
                (302, target),
                "/{route} no longer redirects to the web link {target}"
            );
        }
    }
}
