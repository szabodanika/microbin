use crate::args::{Args, ARGS};
use crate::endpoints::errors::ErrorTemplate;
use crate::pasta::{slug_to_id, Pasta};
use crate::util::auth;
use crate::util::db::update;
use crate::util::misc::{is_web_url, remove_expired, unix_now};
use crate::util::view_grants::{self, Purpose};
use crate::AppState;
use actix_multipart::Multipart;
use actix_web::{get, post, web, Error, HttpRequest, HttpResponse};
use askama::Template;

use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Template)]
#[template(path = "upload.html")]
struct PastaTemplate<'a> {
    pasta: &'a Pasta,
    args: &'a Args,
}

#[derive(Template)]
#[template(path = "burn_warning.html")]
struct BurnWarningTemplate<'a> {
    args: &'a Args,
}

/// How a paste page was asked for.
#[derive(Clone, Copy, PartialEq)]
enum Visit {
    /// The uploader looking at what they just saved: not a read.
    Owner,
    /// Someone, or some link preview bot, opening the address.
    Link,
    /// A form was submitted: a password, or "Show content".
    Submitted,
}

fn pastaresponse(
    data: web::Data<AppState>,
    id: web::Path<String>,
    password: String,
    visit: Visit,
) -> HttpResponse {
    let id = slug_to_id(&id);

    data.check_password_unlocked(id, &password);

    // get access to the pasta collection
    let mut pastas = data.lock_pastas();

    // remove expired pastas (including this one if needed)
    remove_expired(&mut pastas);

    // find the index of the pasta in the collection based on u64 id
    let mut index: usize = 0;
    let mut found: bool = false;
    for (i, pasta) in pastas.iter().enumerate() {
        if Some(pasta.id) == id {
            index = i;
            found = true;
            break;
        }
    }

    if found {
        if pastas[index].encrypt_server && password == *"" {
            return HttpResponse::Found()
                .append_header((
                    "Location",
                    format!("{}/auth/{}", ARGS.public_path_as_str(), pastas[index].id_as_animals()),
                ))
                .finish();
        }

        // a wrong password must not use up a read
        if pastas[index].encrypt_server && !pastas[index].verify_password(&password) {
            return incorrect_password(&pastas[index]);
        }

        if visit == Visit::Link && ARGS.warn_before_burn && pastas[index].is_on_last_read() {
            return HttpResponse::Ok()
                .content_type("text/html; charset=utf-8")
                .body(BurnWarningTemplate { args: &ARGS }.render().unwrap());
        }

        if visit != Visit::Owner {
            // increment read count
            pastas[index].read_count += 1;

            // save the updated read count
            update(Some(&pastas), Some(&pastas[index]));
        }

        // serve pasta in template
        let mut response = HttpResponse::Ok();
        response.content_type("text/html; charset=utf-8");
        // the files this page links to belong to the read just counted
        if pastas[index].burn_after_reads > 0 && pastas[index].has_file() {
            response.cookie(view_grants::issue(Purpose::Viewer, &pastas[index]));
        }
        let response = response.body(
            PastaTemplate {
                pasta: &pastas[index].readable(&password),
                args: &ARGS,
            }
            .render()
            .unwrap(),
        );

        // update last read time
        pastas[index].last_read = unix_now();

        // save the updated read count
        update(Some(&pastas), Some(&pastas[index]));

        return response;
    }

    // otherwise send pasta not found error
    HttpResponse::Ok()
        .content_type("text/html; charset=utf-8")
        .body(ErrorTemplate { args: &ARGS }.render().unwrap())
}

#[post("/upload/{id}")]
pub async fn postpasta(
    data: web::Data<AppState>,
    id: web::Path<String>,
    payload: Multipart,
) -> Result<HttpResponse, Error> {
    let password = auth::password_from_multipart(payload).await?;
    Ok(pastaresponse(data, id, password, Visit::Submitted))
}

#[post("/p/{id}")]
pub async fn postshortpasta(
    data: web::Data<AppState>,
    id: web::Path<String>,
    payload: Multipart,
) -> Result<HttpResponse, Error> {
    let password = auth::password_from_multipart(payload).await?;
    Ok(pastaresponse(data, id, password, Visit::Submitted))
}

#[get("/upload/{id}")]
pub async fn getpasta(
    data: web::Data<AppState>,
    id: web::Path<String>,
    req: HttpRequest,
) -> HttpResponse {
    // the uploader's first look at their own paste does not count as a read
    let visit = match view_grants::redeem(&req, Purpose::Owner, &id) {
        Some(_) => Visit::Owner,
        None => Visit::Link,
    };

    pastaresponse(data, id, String::from(""), visit)
}

#[get("/p/{id}")]
pub async fn getshortpasta(data: web::Data<AppState>, id: web::Path<String>) -> HttpResponse {
    pastaresponse(data, id, String::from(""), Visit::Link)
}

fn urlresponse(data: web::Data<AppState>, id: web::Path<String>) -> HttpResponse {
    // get access to the pasta collection
    let mut pastas = data.lock_pastas();

    let id = slug_to_id(&id);

    // remove expired pastas (including this one if needed)
    remove_expired(&mut pastas);

    // find the index of the pasta in the collection based on u64 id
    let mut index: usize = 0;
    let mut found: bool = false;

    for (i, pasta) in pastas.iter().enumerate() {
        if Some(pasta.id) == id {
            index = i;
            found = true;
            break;
        }
    }

    if found {
        // this route takes no password, so it cannot open encrypted pastes
        if pastas[index].encrypt_server {
            return HttpResponse::Found()
                .append_header((
                    "Location",
                    format!("{}/auth/{}", ARGS.public_path_as_str(), pastas[index].id_as_animals()),
                ))
                .finish();
        }

        // increment read count
        pastas[index].read_count += 1;

        // save the updated read count
        update(Some(&pastas), Some(&pastas[index]));

        // send redirect if it's a url pasta
        if pastas[index].pasta_type == "url" && is_web_url(&pastas[index].content) {
            let response = HttpResponse::Found()
                .append_header(("Location", String::from(&pastas[index].content)))
                .finish();

            // get current unix time in seconds
            let timenow: i64 = match SystemTime::now().duration_since(UNIX_EPOCH) {
                Ok(n) => n.as_secs(),
                Err(_) => {
                    log::error!("SystemTime before UNIX EPOCH!");
                    0
                }
            } as i64;

            // update last read time
            pastas[index].last_read = timenow;

            // save the updated read count
            update(Some(&pastas), Some(&pastas[index]));

            return response;
        // send error if we're trying to open a non-url pasta as a redirect
        } else {
            return HttpResponse::Ok()
                .content_type("text/html; charset=utf-8")
                .body(ErrorTemplate { args: &ARGS }.render().unwrap());
        }
    }

    // otherwise send pasta not found error
    HttpResponse::Ok()
        .content_type("text/html; charset=utf-8")
        .body(ErrorTemplate { args: &ARGS }.render().unwrap())
}

#[get("/url/{id}")]
pub async fn redirecturl(data: web::Data<AppState>, id: web::Path<String>) -> HttpResponse {
    urlresponse(data, id)
}

#[get("/u/{id}")]
pub async fn shortredirecturl(data: web::Data<AppState>, id: web::Path<String>) -> HttpResponse {
    urlresponse(data, id)
}

#[get("/raw/{id}")]
pub async fn getrawpasta(
    data: web::Data<AppState>,
    id: web::Path<String>,
) -> Result<HttpResponse, Error> {
    // get access to the pasta collection
    let mut pastas = data.lock_pastas();

    let id = slug_to_id(&id);

    // remove expired pastas (including this one if needed)
    remove_expired(&mut pastas);

    // find the index of the pasta in the collection based on u64 id
    let mut index: usize = 0;
    let mut found: bool = false;
    for (i, pasta) in pastas.iter().enumerate() {
        if Some(pasta.id) == id {
            index = i;
            found = true;
            break;
        }
    }

    if found {
        if pastas[index].encrypt_server {
            return Ok(HttpResponse::Found()
                .append_header((
                    "Location",
                    format!("{}/auth_raw/{}", ARGS.public_path_as_str(), pastas[index].id_as_animals()),
                ))
                .finish());
        }

        // increment read count
        pastas[index].read_count += 1;

        // save the updated read count
        update(Some(&pastas), Some(&pastas[index]));

        // get current unix time in seconds
        let timenow: i64 = match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(n) => n.as_secs(),
            Err(_) => {
                log::error!("SystemTime before UNIX EPOCH!");
                0
            }
        } as i64;

        // update last read time
        pastas[index].last_read = timenow;

        // send raw content of pasta
        let response = Ok(HttpResponse::Ok()
            .content_type("text/plain; charset=utf-8")
            .body(pastas[index].content.to_owned()));

        return response;
    }

    // otherwise send pasta not found error as raw text
    Ok(HttpResponse::NotFound()
        .content_type("text/html; charset=utf-8")
        .body(String::from("Upload not found! :-(")))
}

#[post("/raw/{id}")]
pub async fn postrawpasta(
    data: web::Data<AppState>,
    id: web::Path<String>,
    payload: Multipart,
) -> Result<HttpResponse, Error> {
    let password = auth::password_from_multipart(payload).await?;

    let id = slug_to_id(&id);

    data.check_password_unlocked(id, &password);

    // get access to the pasta collection
    let mut pastas = data.lock_pastas();

    // remove expired pastas (including this one if needed)
    remove_expired(&mut pastas);

    // find the index of the pasta in the collection based on u64 id
    let mut index: usize = 0;
    let mut found: bool = false;
    for (i, pasta) in pastas.iter().enumerate() {
        if Some(pasta.id) == id {
            index = i;
            found = true;
            break;
        }
    }

    if found {
        if pastas[index].encrypt_server && password == *"" {
            return Ok(HttpResponse::Found()
                .append_header((
                    "Location",
                    format!("{}/auth/{}", ARGS.public_path_as_str(), pastas[index].id_as_animals()),
                ))
                .finish());
        }

        if pastas[index].encrypt_server && !pastas[index].verify_password(&password) {
            return Ok(incorrect_password(&pastas[index]));
        }

        // increment read count
        pastas[index].read_count += 1;

        // save the updated read count
        update(Some(&pastas), Some(&pastas[index]));

        // get current unix time in seconds
        let timenow: i64 = match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(n) => n.as_secs(),
            Err(_) => {
                log::error!("SystemTime before UNIX EPOCH!");
                0
            }
        } as i64;

        // update last read time
        pastas[index].last_read = timenow;

        // save the updated read count
        update(Some(&pastas), Some(&pastas[index]));

        // send raw content of pasta
        let response = Ok(HttpResponse::Ok()
            .content_type("text/plain; charset=utf-8")
            .body(pastas[index].readable(&password).content));

        return response;
    }

    // otherwise send pasta not found error as raw text
    Ok(HttpResponse::NotFound()
        .content_type("text/html; charset=utf-8")
        .body(String::from("Upload not found! :-(")))
}

fn incorrect_password(pasta: &Pasta) -> HttpResponse {
    HttpResponse::Found()
        .append_header((
            "Location",
            format!("{}/auth/{}/incorrect", ARGS.public_path_as_str(), pasta.id_as_animals()),
        ))
        .finish()
}
