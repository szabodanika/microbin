//! Stored XSS in the paste view page (upload.html was rendered with escaping off).
//! GHSA-qg38, pj72, mxxq, 85wq, 2cxr, phmf, fcx3 and MICR-2026-001-A.
//!
//! Every test asserts the secure behaviour: it accepts any fix (HTML escaping,
//! JS escaping, filename sanitising, rejecting the upload input) and fails only
//! if attacker bytes reach the page as markup or script.

mod common;

use common::{Form, Server, STATUS_OK};

const STATUS_CLIENT_ERROR: std::ops::Range<u16> = 400..500;
/// Kept by every plausible sanitiser, so its presence proves the page really
/// lists the hostile file and the test is not passing on an empty page.
const MARKER: &str = "xssmarker";
const SECRET_KEY: &str = "0123456789abcdef";
const CONTENT_SCRIPT_START: &str = "var content = `";
const CONTENT_SCRIPT_END: &str = "\n  const contentElement";

fn upload_files(server: &Server, names: &[&str]) -> String {
    let form = names
        .iter()
        .fold(Form::new().text("privacy", "public"), |form, name| {
            form.file(name, b"harmless bytes")
        });
    server.create(&form)
}

fn view(server: &Server, slug: &str) -> String {
    let reply = server.get(&format!("/upload/{slug}"));
    assert_eq!(reply.status, STATUS_OK, "view of {slug}: {}", reply.text());
    reply.text()
}

/// Secret pastes show their page only after a password POST, with the key the
/// attacker chose while uploading.
fn view_secret(server: &Server, slug: &str) -> String {
    let form = Form::password(SECRET_KEY);
    let reply = server.post(&format!("/upload/{slug}"), &form);
    assert_eq!(reply.status, STATUS_OK, "secret view of {slug}: {}", reply.text());
    reply.text()
}

/// The lines around the first occurrence of `needle`, for failure messages.
fn context(html: &str, needle: &str) -> String {
    match html.find(needle) {
        Some(at) => {
            let start = html[..at].rfind('\n').map_or(0, |i| i + 1);
            let end = html[at..].find('\n').map_or(html.len(), |i| at + i);
            format!("{:?}", &html[start..end])
        }
        None => String::from("<not found>"),
    }
}

fn assert_absent(html: &str, raw: &str, what: &str) {
    assert!(
        !html.contains(raw),
        "XSS [{what}]: attacker markup {raw:?} is in the page unescaped, at line {}",
        context(html, raw)
    );
}

fn assert_file_listed(html: &str) {
    assert!(
        html.to_lowercase().contains(MARKER),
        "the page does not list the uploaded file at all:\n{html}"
    );
}

/// Splits a JS source that starts just after an opening quote into the string
/// body and whatever follows the first unescaped closing quote.
fn split_js_string(source: &str, quote: char) -> Option<(&str, &str)> {
    let mut escaped = false;
    for (i, c) in source.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == quote {
            return Some((&source[..i], &source[i + quote.len_utf8()..]));
        } else if c == '\n' && quote != '`' {
            return None;
        }
    }
    None
}

/// If the page writes a string literal right after `prefix`, the literal must be
/// followed by `expected_tail`; anything else means the value closed the string.
fn assert_js_literal_closed_by_template(html: &str, prefix: &str, expected_tail: &str) {
    let Some(at) = html.find(prefix) else {
        return; // the fix no longer writes this value into the script
    };
    let source = &html[at + prefix.len()..];
    let Some(quote) = source.chars().next().filter(|c| "'\"`".contains(*c)) else {
        return; // not a string literal any more (read from the DOM, JSON, ...)
    };
    let tail = split_js_string(&source[1..], quote).map(|(_, tail)| tail);
    assert!(
        tail.is_some_and(|tail| tail.starts_with(expected_tail)),
        "XSS [JS string breakout]: the literal after {prefix:?} is terminated by attacker \
         input, script line: {}",
        context(html, prefix)
    );
}

#[test]
fn tab_separated_tag_in_filename_is_not_markup() {
    let server = Server::start();
    // .txt: plain file row. .png / .mp4: the image and video branches.
    for extension in ["txt", "png", "mp4"] {
        let name = format!("{MARKER}<svg\tonload=alert(1)>.{extension}");
        let html = view(&server, &upload_files(&server, &[&name]));
        assert_file_listed(&html);
        assert_absent(&html, "<svg\tonload", &format!("single .{extension} file"));
    }
}

#[test]
fn tab_separated_tag_is_not_markup_in_gallery_and_list_views() {
    let server = Server::start();
    let name = format!("{MARKER}<svg\tonload=alert(1)>.txt");
    for names in [["first.txt", name.as_str()], [name.as_str(), "second.txt"]] {
        let html = view(&server, &upload_files(&server, &names));
        assert_file_listed(&html);
        assert_absent(&html, "<svg\tonload", "attachments gallery/table");
    }
}

#[test]
fn quote_in_filename_cannot_break_out_of_an_attribute() {
    let server = Server::start();
    // closes title="..." / data-filename="..." and adds a self-firing handler
    let name = format!("{MARKER}\"autofocus=\"\"onfocus=\"alert(1)");
    let html = view(&server, &upload_files(&server, &["first.txt", &name]));
    assert_file_listed(&html);
    assert_absent(&html, "\"onfocus=\"alert(1)", "title / data-filename attribute");
}

#[test]
fn file_extension_label_is_not_markup() {
    let server = Server::start();
    // The gallery prints the extension upper-cased; character references survive
    // that, so the handler below still runs alert() in a browser.
    let name = format!("{MARKER}.<img\tsrc\tonerror=&#x61;&#x6c;&#x65;&#x72;&#x74;(1)>");
    let html = view(&server, &upload_files(&server, &["first.txt", &name]));
    assert_file_listed(&html);
    assert_absent(&html, "<IMG\tSRC\tONERROR", "upper-cased extension label");
    assert_absent(&html, "<img\tsrc\tonerror", "filename next to the extension label");
}

#[test]
fn filename_in_secret_paste_cannot_leave_markup_or_script_string() {
    let server = Server::start();
    let breakout = format!("';}});alert('{MARKER}');(()=>{{var\tz='");
    let tag = format!("{MARKER}<svg\tonload=alert(1)>.bin");
    for name in [breakout, tag] {
        let slug = server.create(
            &Form::new()
                .text("privacy", "secret")
                .text("random_key", SECRET_KEY)
                .file(&name, b"ciphertext"),
        );
        let html = view_secret(&server, &slug);
        assert_file_listed(&html);
        assert_absent(&html, "<svg\tonload", "secret paste download button");
        assert_js_literal_closed_by_template(&html, "tempAnchorEl.download = ", ";\n");
    }
}

#[test]
fn encrypted_random_key_cannot_leave_its_script_string() {
    let server = Server::start();
    let payloads = [
        "\"</script><script>alert('key')</script>",
        "\");});alert('key');(async()=>{String(\"",
    ];
    for payload in payloads {
        let form = Form::new()
            .text("privacy", "secret")
            .text("random_key", SECRET_KEY)
            .text("encrypted_random_key", payload)
            .file("report.bin", b"ciphertext");
        let reply = server.post("/upload", &form);
        if STATUS_CLIENT_ERROR.contains(&reply.status) {
            continue; // refusing a malformed key is a valid fix
        }
        let slug = server.create(&form);
        let html = view_secret(&server, &slug);
        assert_absent(&html, "<script>alert('key')</script>", "encrypted_random_key");
        assert_js_literal_closed_by_template(
            &html,
            "decryptWithPassword(passwordField.value.trim(), ",
            ");\n",
        );
    }
}

/// Removes tags and decodes the character references an HTML escaper produces.
fn visible_text(html: &str) -> String {
    let mut text = String::new();
    let mut inside_tag = false;
    for c in html.chars() {
        match c {
            '<' => inside_tag = true,
            '>' if inside_tag => inside_tag = false,
            _ if !inside_tag => text.push(c),
            _ => {}
        }
    }
    decode_entities(&text)
}

fn decode_entities(text: &str) -> String {
    const ENTITIES: [(&str, &str); 7] = [
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&#x27;", "'"),
        ("&#x2F;", "/"),
        ("&amp;", "&"), // last, so a doubly escaped value stays visibly escaped
    ];
    ENTITIES
        .iter()
        .fold(text.to_string(), |text, (from, to)| text.replace(from, to))
}

fn between<'a>(html: &'a str, start: &str, end: &str) -> &'a str {
    let from = html
        .find(start)
        .unwrap_or_else(|| panic!("{start:?} missing from page:\n{html}"))
        + start.len();
    let length = html[from..]
        .find(end)
        .unwrap_or_else(|| panic!("{end:?} missing after {start:?}:\n{html}"));
    &html[from..from + length]
}

/// What the `Copy Text` button would copy: the template literal evaluated by
/// JavaScript (backslash escapes removed) and then entity-decoded.
fn script_content(html: &str) -> String {
    if !html.contains(CONTENT_SCRIPT_START) {
        panic!("the page no longer embeds content as {CONTENT_SCRIPT_START:?}; adapt this test:\n{html}");
    }
    let from = html.find(CONTENT_SCRIPT_START).unwrap() + CONTENT_SCRIPT_START.len();
    let (literal, tail) = split_js_string(&html[from..], '`')
        .unwrap_or_else(|| panic!("unterminated content literal:\n{html}"));
    assert!(
        tail.starts_with(CONTENT_SCRIPT_END),
        "XSS [content]: the content closed its own template literal, after it comes {:?}",
        tail.lines().next()
    );
    let mut evaluated = String::new();
    let mut chars = literal.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            evaluated.extend(chars.next());
            continue;
        }
        assert!(
            !(c == '$' && chars.peek() == Some(&'{')),
            "XSS [content]: live ${{...}} interpolation in the template literal: {literal:?}"
        );
        evaluated.push(c);
    }
    decode_entities(&evaluated)
}

#[test]
fn hostile_looking_text_stays_inert_and_renders_exactly() {
    let server = Server::start();
    let contents = [
        r"\` - alert(/XSS/);//", // CVE-2023-27075
        r"a <b>bold</b> & `tick` ${alert(1)} $HOME C:\temp\new </script><script>alert(2)</script>",
    ];
    // "" and "txt": highlighter path; "auto": raw <code> block filled by script.
    for syntax in ["", "txt", "auto"] {
        for content in contents {
            let slug = server.create(
                &Form::new()
                    .text("privacy", "public")
                    .text("syntax_highlight", syntax)
                    .text("content", content),
            );
            let html = view(&server, &slug);
            assert_absent(&html, "<script>alert(2)</script>", "paste content");
            assert_eq!(
                script_content(&html),
                content,
                "Copy Text would copy something else (syntax {syntax:?}), double or broken escaping"
            );
            if syntax != "auto" {
                let code = between(&html, "<code id=\"code\">", "</code></pre>");
                assert_eq!(
                    visible_text(code).trim(),
                    content,
                    "visible text differs (syntax {syntax:?}), raw block: {code:?}"
                );
            }
        }
    }
}

#[test]
fn ordinary_filenames_render_and_download() {
    let server = Server::start();
    let names = ["Q&A_(final)-v2.txt", "résumé.2026.pdf"];
    let slug = upload_files(&server, &names);
    let html = view(&server, &slug);
    let text = visible_text(&html);
    for name in names {
        assert!(
            text.contains(name),
            "{name:?} is not shown correctly (double escaped or mangled):\n{html}"
        );
    }
    let gallery_links = html.matches(&format!("/file/{slug}?fname=")).count();
    assert!(gallery_links >= names.len(), "download links missing:\n{html}");
}
