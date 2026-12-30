//! GHSA-67w4, GHSA-rhvj, GHSA-ghpp: burn-after-reads must cover attached files.

mod common;

use common::{Form, Reply, Server};

const SECRET: &str = "BURN-ME-SECRET-FILE-BYTES";
const PASSWORD: &str = "file-password";
const BURN_ONCE: &str = "1";
const BURN_TEN: &str = "10";

fn file_paste(burn_after: &str, filename: &str) -> Form {
    Form::new()
        .text("privacy", "public")
        .text("burn_after", burn_after)
        .file(filename, SECRET.as_bytes())
}

fn encrypted_file_paste(burn_after: &str) -> Form {
    Form::private(PASSWORD)
        .text("content", "note next to the file")
        .text("burn_after", burn_after)
        .file("secret.bin", SECRET.as_bytes())
}

fn password_form() -> Form {
    Form::new().text("password", PASSWORD)
}

fn assert_served(reply: &Reply, what: &str) {
    assert!(
        reply.status == 200 && reply.contains(SECRET),
        "{what}: expected the file, got status {} with {} bytes: {:.200}",
        reply.status,
        reply.body.len(),
        reply.text()
    );
}

fn assert_burned(reply: &Reply, what: &str) {
    assert!(
        !reply.contains(SECRET),
        "{what}: the file must be gone after its burn limit, but status {} returned {} bytes \
         containing the secret",
        reply.status,
        reply.body.len()
    );
}

/// Every file URL the paste page itself embeds or links.
fn file_links(page: &str, slug: &str) -> Vec<String> {
    let mut links: Vec<String> = ["href=\"", "src=\""]
        .iter()
        .flat_map(|attribute| page.split(attribute).skip(1))
        .filter_map(|rest| rest.split('"').next())
        .filter(|url| url.contains(&format!("/file/{slug}")))
        .map(|url| url.replace("&amp;", "&"))
        .collect();
    links.sort();
    links.dedup();
    links
}

#[test]
fn direct_file_download_uses_up_burn_after_one() {
    let server = Server::start();
    let slug = server.create(&file_paste(BURN_ONCE, "secret.bin"));

    assert_served(&server.get(&format!("/file/{slug}")), "first GET /file");
    assert_burned(&server.get(&format!("/file/{slug}")), "second GET /file");
    assert_burned(&server.get(&format!("/archive/{slug}")), "GET /archive after /file");
}

#[test]
fn archive_download_uses_up_burn_after_one() {
    let server = Server::start();
    let slug = server.create(&file_paste(BURN_ONCE, "secret.bin"));

    assert_served(&server.get(&format!("/archive/{slug}")), "first GET /archive");
    assert_burned(&server.get(&format!("/archive/{slug}")), "second GET /archive");
    assert_burned(&server.get(&format!("/file/{slug}")), "GET /file after /archive");
}

#[test]
fn secure_file_download_uses_up_burn_after_one() {
    let server = Server::start();
    let slug = server.create(&encrypted_file_paste(BURN_ONCE));
    let path = format!("/secure_file/{slug}");

    assert_served(&server.post(&path, &password_form()), "first POST /secure_file");
    assert_burned(&server.post(&path, &password_form()), "second POST /secure_file");
}

#[test]
fn burn_after_ten_allows_exactly_ten_direct_downloads() {
    let server = Server::start();
    let slug = server.create(&file_paste(BURN_TEN, "secret.bin"));

    for download in 1..=10 {
        assert_served(
            &server.get(&format!("/file/{slug}")),
            &format!("download {download} of 10"),
        );
    }
    assert_burned(&server.get(&format!("/file/{slug}")), "download 11 of a burn-after-10");
}

/// Views a burn-after-1 paste once, then fetches what the page links to, first as
/// a stranger without cookies and then as the viewer.
fn assert_viewer_gets_linked_files(filenames: &[&str]) {
    let server = Server::start();
    let form = filenames[1..]
        .iter()
        .fold(file_paste(BURN_ONCE, filenames[0]), |form, name| {
            form.file(name, SECRET.as_bytes())
        });
    let slug = server.create(&form);

    let page = server.get(&format!("/upload/{slug}"));
    assert_eq!(page.status, 200, "the one allowed page view: {}", page.text());
    let links = file_links(&page.text(), &slug);
    assert_eq!(
        links.iter().filter(|l| !l.contains("preview=true")).count(),
        filenames.len(),
        "page should link every attached file {filenames:?}, found {links:?}"
    );

    for link in &links {
        assert_burned(&server.get(link), &format!("stranger without cookie, {link}"));
    }
    let cookies = page.cookies();
    for link in links.iter().filter(|l| !l.contains("preview=true")) {
        let reply = server.get_with(link, &[("Cookie", &cookies)]);
        assert_served(
            &reply,
            &format!("viewer of the page fetching {link} with cookies {cookies:?}"),
        );
    }
}

#[test]
fn page_viewer_can_download_the_burned_file_once() {
    assert_viewer_gets_linked_files(&["secret.bin"]);
}

#[test]
fn page_viewer_can_load_the_burned_image_once() {
    assert_viewer_gets_linked_files(&["picture.png"]);
}

#[test]
fn page_viewer_can_load_every_burned_attachment_once() {
    assert_viewer_gets_linked_files(&["picture.png", "secret.bin"]);
}

#[test]
fn viewer_of_encrypted_paste_can_download_the_burned_file_once() {
    let server = Server::start();
    let slug = server.create(&encrypted_file_paste(BURN_ONCE));
    let path = format!("/secure_file/{slug}");

    let page = server.post(&format!("/upload/{slug}"), &password_form());
    assert_eq!(page.status, 200, "the one allowed page view: {}", page.text());

    assert_burned(
        &server.post(&path, &password_form()),
        "stranger with the password but without the viewer's cookie",
    );
    let cookies = page.cookies();

    // the browser's route: the page's file link, the password form, then the download
    let links = file_links(&page.text(), &slug);
    assert_eq!(links.len(), 1, "page should link the encrypted file: {links:?}");
    let redirect = server.get_with(&links[0], &[("Cookie", &cookies)]);
    assert!(
        redirect.status == 302 && redirect.location().ends_with(&format!("/auth_file/{slug}")),
        "viewer following {} got status {} location {:?}",
        links[0],
        redirect.status,
        redirect.location()
    );
    let prompt = server.get_with(redirect.location(), &[("Cookie", &cookies)]);
    assert!(
        prompt.contains(&format!("/secure_file/{slug}")),
        "viewer got no password form for the file: status {}",
        prompt.status
    );

    let reply = server.post_with(&path, &password_form(), &[("Cookie", &cookies)]);
    assert_served(
        &reply,
        &format!("viewer downloading the encrypted file with cookies {cookies:?}"),
    );
}

#[test]
fn viewer_cookie_of_one_paste_does_not_open_another() {
    let server = Server::start();
    let first = server.create(&file_paste(BURN_ONCE, "secret.bin"));
    let second = server.create(&file_paste(BURN_ONCE, "secret.bin"));
    let first_page = server.get(&format!("/upload/{first}"));
    let second_page = server.get(&format!("/upload/{second}"));
    assert_eq!((first_page.status, second_page.status), (200, 200));

    let reply = server.get_with(
        &format!("/file/{second}"),
        &[("Cookie", &first_page.cookies())],
    );
    assert_burned(&reply, "second paste's file with the first paste's cookie");
}
