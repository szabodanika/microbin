//! Issue #225: submitting an incorrect password when editing a password-protected
//! paste must show an error while preserving the user's edited draft content
//! safely (HTML-escaped) without modifying or leaking the stored paste.

mod common;

use common::{private_paste, Form, Reply, Server, STATUS_FOUND, STATUS_OK};

const PASSWORD: &str = "correct-password";
const WRONG_PASSWORD: &str = "wrong";
const ORIGINAL: &str = "original";
const DRAFT_XSS: &str = "my updated draft <script>alert(1)</script>";
const DRAFT_TEXTAREA_BREAKOUT: &str = "my updated draft </textarea><script>alert(1)</script>";
const STATUS_FORBIDDEN: u16 = 403;
const STATUS_TOO_MANY_REQUESTS: u16 = 429;
const ALLOWED_FAILURES: usize = 10;

fn readonly_paste(content: &str, password: &str) -> Form {
    Form::new()
        .text("content", content)
        .text("privacy", "readonly")
        .text("plain_key", password)
}

fn decode_html_entities(text: &str) -> String {
    const ENTITIES: [(&str, &str); 8] = [
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&#x27;", "'"),
        ("&#x2f;", "/"),
        ("&#x2F;", "/"),
        ("&amp;", "&"),
    ];
    ENTITIES
        .iter()
        .fold(text.to_string(), |acc, (from, to)| acc.replace(from, to))
}

fn extract_textarea_content(html: &str) -> String {
    let textarea_pos = html
        .find("<textarea")
        .unwrap_or_else(|| panic!("expected <textarea in response:\n{html}"));
    let after_open = &html[textarea_pos..];
    let content_start = after_open
        .find('>')
        .unwrap_or_else(|| panic!("unclosed <textarea tag:\n{html}"))
        + 1;
    let rest = &after_open[content_start..];
    let content_end = rest
        .find("</textarea>")
        .unwrap_or_else(|| panic!("missing </textarea> closing tag:\n{html}"));
    rest[..content_end].to_string()
}

fn assert_wrong_password_preserves_draft(
    reply: &Reply,
    expected_action: &str,
    expected_draft: &str,
    forbidden_raw_snippet: &str,
) {
    assert_eq!(
        reply.status,
        STATUS_FORBIDDEN,
        "wrong password on edit must return 403 with re-rendered form (not redirect), got status {} location {:?}:\n{}",
        reply.status,
        reply.location(),
        reply.text()
    );
    let html = reply.text();
    assert!(
        html.contains("Incorrect password."),
        "expected 'Incorrect password.' message in response:\n{html}"
    );
    assert!(
        html.contains(&format!("action=\"{expected_action}\"")),
        "expected form action {expected_action:?} in response:\n{html}"
    );
    assert!(
        !html.contains(forbidden_raw_snippet),
        "XSS: raw unescaped snippet {forbidden_raw_snippet:?} appeared in response:\n{html}"
    );
    let raw_textarea = extract_textarea_content(&html);
    assert_eq!(
        decode_html_entities(&raw_textarea),
        expected_draft,
        "textarea must preserve the user's submitted draft (raw textarea: {raw_textarea:?})"
    );
}

#[test]
fn readonly_edit_with_wrong_password_preserves_draft_and_later_saves_with_right_password() {
    let server = Server::start();
    let slug = server.create(&readonly_paste(ORIGINAL, PASSWORD));
    let before_rows = server.stored_pastas();

    let wrong_reply = server.post(
        &format!("/edit/{slug}"),
        &Form::password(WRONG_PASSWORD).text("content", DRAFT_XSS),
    );
    assert_wrong_password_preserves_draft(
        &wrong_reply,
        &format!("/edit/{slug}"),
        DRAFT_XSS,
        "<script>alert(1)</script>",
    );
    assert!(
        !wrong_reply.contains(WRONG_PASSWORD),
        "wrong password must not be echoed back into the form"
    );

    // Stored paste must remain completely unchanged.
    assert_eq!(server.stored_pastas(), before_rows);
    assert_eq!(server.get(&format!("/raw/{slug}")).text(), ORIGINAL);

    // Resubmitting the preserved draft with the correct password saves it.
    let preserved_draft = decode_html_entities(&extract_textarea_content(&wrong_reply.text()));
    let ok_reply = server.post(
        &format!("/edit/{slug}"),
        &Form::password(PASSWORD).text("content", &preserved_draft),
    );
    assert_eq!(ok_reply.status, STATUS_FOUND);
    assert_eq!(ok_reply.location(), format!("/upload/{slug}"));
    assert_eq!(server.get(&format!("/raw/{slug}")).text(), DRAFT_XSS);
}

#[test]
fn private_edit_with_wrong_password_preserves_draft_without_leaking_stored_content() {
    let server = Server::start();
    let slug = server.create(&private_paste(ORIGINAL, PASSWORD));
    let before_rows = server.stored_pastas();
    let stored_ciphertext = before_rows[0].content.clone();

    // First verify normal entry to edit page with right password works.
    let open_edit = server.post(&format!("/edit_private/{slug}"), &Form::password(PASSWORD));
    assert_eq!(open_edit.status, STATUS_OK);
    assert!(open_edit.contains(ORIGINAL));
    assert!(open_edit.contains(&format!("action=\"/submit_edit_private/{slug}\"")));

    // Submit edited content with wrong password.
    let wrong_reply = server.post(
        &format!("/submit_edit_private/{slug}"),
        &Form::password(WRONG_PASSWORD).text("content", DRAFT_TEXTAREA_BREAKOUT),
    );
    assert_wrong_password_preserves_draft(
        &wrong_reply,
        &format!("/submit_edit_private/{slug}"),
        DRAFT_TEXTAREA_BREAKOUT,
        "</textarea><script>alert(1)</script>",
    );
    // Must never leak the real stored plaintext or ciphertext.
    assert!(
        !wrong_reply.contains(ORIGINAL),
        "must not leak stored plaintext on wrong password"
    );
    assert!(
        !wrong_reply.contains(&stored_ciphertext),
        "must not leak stored ciphertext on wrong password"
    );

    // Direct POST /edit/{slug} on a private paste with wrong password must also
    // preserve only the caller's draft and never leak stored content or ciphertext.
    let direct_wrong = server.post(
        &format!("/edit/{slug}"),
        &Form::password(WRONG_PASSWORD).text("content", DRAFT_XSS),
    );
    assert_wrong_password_preserves_draft(
        &direct_wrong,
        &format!("/edit/{slug}"),
        DRAFT_XSS,
        "<script>alert(1)</script>",
    );
    assert!(!direct_wrong.contains(ORIGINAL));
    assert!(!direct_wrong.contains(&stored_ciphertext));

    // Stored paste in DB and decrypted output must be untouched.
    assert_eq!(server.stored_pastas(), before_rows);
    let raw_before = server.post(&format!("/raw/{slug}"), &Form::password(PASSWORD));
    assert_eq!(raw_before.status, STATUS_OK);
    assert_eq!(raw_before.text(), ORIGINAL);

    // Resubmitting the preserved draft with the correct password updates the paste.
    let preserved_draft = decode_html_entities(&extract_textarea_content(&wrong_reply.text()));
    let ok_reply = server.post(
        &format!("/submit_edit_private/{slug}"),
        &Form::password(PASSWORD).text("content", &preserved_draft),
    );
    assert_eq!(ok_reply.status, STATUS_FOUND);
    assert_eq!(ok_reply.location(), format!("/auth/{slug}/success"));

    let raw_after = server.post(&format!("/raw/{slug}"), &Form::password(PASSWORD));
    assert_eq!(raw_after.status, STATUS_OK);
    assert_eq!(raw_after.text(), DRAFT_TEXTAREA_BREAKOUT);
}

#[test]
fn missing_or_empty_password_preserves_draft_and_rejects_edit() {
    let server = Server::start();
    let ro_slug = server.create(&readonly_paste(ORIGINAL, PASSWORD));
    let priv_slug = server.create(&private_paste(ORIGINAL, PASSWORD));
    let before_rows = server.stored_pastas();

    for (path, form) in [
        (
            format!("/edit/{ro_slug}"),
            Form::new().text("content", DRAFT_XSS),
        ),
        (
            format!("/edit/{ro_slug}"),
            Form::password("").text("content", DRAFT_XSS),
        ),
        (
            format!("/submit_edit_private/{priv_slug}"),
            Form::new().text("content", DRAFT_XSS),
        ),
        (
            format!("/submit_edit_private/{priv_slug}"),
            Form::password("").text("content", DRAFT_XSS),
        ),
    ] {
        let reply = server.post(&path, &form);
        assert_wrong_password_preserves_draft(
            &reply,
            &path,
            DRAFT_XSS,
            "<script>alert(1)</script>",
        );
        assert!(
            !reply.contains(ORIGINAL),
            "must not reveal stored original content on missing/empty password at {path}"
        );
    }

    assert_eq!(server.stored_pastas(), before_rows);
}

#[test]
fn correct_password_edit_succeeds_for_readonly_and_private_pastes() {
    let server = Server::start();

    let ro_slug = server.create(&readonly_paste(ORIGINAL, PASSWORD));
    let ro_reply = server.post(
        &format!("/edit/{ro_slug}"),
        &Form::password(PASSWORD).text("content", "updated readonly"),
    );
    assert_eq!(ro_reply.status, STATUS_FOUND);
    assert_eq!(ro_reply.location(), format!("/upload/{ro_slug}"));
    assert_eq!(
        server.get(&format!("/raw/{ro_slug}")).text(),
        "updated readonly"
    );

    let priv_slug = server.create(&private_paste(ORIGINAL, PASSWORD));
    let priv_reply = server.post(
        &format!("/submit_edit_private/{priv_slug}"),
        &Form::password(PASSWORD).text("content", "updated private"),
    );
    assert_eq!(priv_reply.status, STATUS_FOUND);
    assert_eq!(priv_reply.location(), format!("/auth/{priv_slug}/success"));
    let raw = server.post(&format!("/raw/{priv_slug}"), &Form::password(PASSWORD));
    assert_eq!(raw.status, STATUS_OK);
    assert_eq!(raw.text(), "updated private");
}

#[test]
fn non_editable_paste_cannot_be_edited() {
    let server = Server::start_with(&[("MICROBIN_EDITABLE", "false")]);
    let ro_slug = server.create(&readonly_paste(ORIGINAL, PASSWORD));
    let priv_slug = server.create(&private_paste(ORIGINAL, PASSWORD));
    let before_rows = server.stored_pastas();

    let get_reply = server.get(&format!("/edit/{ro_slug}"));
    assert_eq!(get_reply.status, STATUS_FOUND);
    assert_eq!(get_reply.location(), "/");

    for path in [
        format!("/edit/{ro_slug}"),
        format!("/submit_edit_private/{priv_slug}"),
    ] {
        for password in [WRONG_PASSWORD, PASSWORD] {
            let reply = server.post(&path, &Form::password(password).text("content", DRAFT_XSS));
            assert!(
                !reply.contains("<textarea"),
                "non-editable paste must not render edit form at {path}"
            );
            assert!(
                !reply.contains(DRAFT_XSS),
                "non-editable paste must not echo submitted draft at {path}"
            );
        }
    }

    assert_eq!(server.stored_pastas(), before_rows);
    assert_eq!(server.get(&format!("/raw/{ro_slug}")).text(), ORIGINAL);
}

#[test]
fn wrong_password_on_edit_routes_remains_rate_limited() {
    for (route, form_builder) in [
        ("edit", readonly_paste as fn(&str, &str) -> Form),
        (
            "submit_edit_private",
            private_paste as fn(&str, &str) -> Form,
        ),
    ] {
        let server = Server::start();
        let slug = server.create(&form_builder(ORIGINAL, PASSWORD));

        let statuses: Vec<u16> = (1..=12)
            .map(|attempt| {
                server
                    .post(
                        &format!("/{route}/{slug}"),
                        &Form::password(&format!("wrong-{attempt}")).text("content", "draft"),
                    )
                    .status
            })
            .collect();

        let (allowed, excess) = statuses.split_at(ALLOWED_FAILURES);
        assert!(
            allowed.iter().all(|&s| s == STATUS_FORBIDDEN),
            "/{route}: first {ALLOWED_FAILURES} wrong passwords should return 403, got {statuses:?}"
        );
        assert!(
            excess.iter().all(|&s| s == STATUS_TOO_MANY_REQUESTS),
            "/{route}: excess wrong passwords must be rate limited with 429, got {statuses:?}"
        );
    }
}
