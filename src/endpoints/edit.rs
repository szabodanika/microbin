use crate::args::Args;
use crate::endpoints::errors::ErrorTemplate;
use crate::pasta::slug_to_id;
use crate::util::crypto::Key;
use crate::util::db::update;
use crate::util::misc::remove_expired;
use crate::util::multipart::text_field;
use crate::{AppState, Pasta, ARGS};
use actix_multipart::Multipart;
use actix_web::{get, post, web, Error, HttpResponse};
use askama::Template;
use futures::TryStreamExt;

#[derive(Template)]
#[template(path = "edit.html")]
struct EditTemplate<'a> {
    pasta: &'a Pasta,
    content: &'a str,
    args: &'a Args,
    path: &'a str,
    status: &'a str,
}

#[get("/edit/{id}")]
pub async fn get_edit(data: web::Data<AppState>, id: web::Path<String>) -> HttpResponse {
    let mut pastas = data.lock_pastas();

    let id = slug_to_id(&id);

    remove_expired(&mut pastas);

    for pasta in pastas.iter() {
        if Some(pasta.id) == id {
            if !pasta.editable {
                return HttpResponse::Found()
                    .append_header(("Location", format!("{}/", ARGS.public_path_as_str())))
                    .finish();
            }

            if pasta.encrypt_server {
                return HttpResponse::Found()
                    .append_header((
                        "Location",
                        format!("{}/auth_edit_private/{}", ARGS.public_path_as_str(), pasta.id_as_animals()),
                    ))
                    .finish();
            }

            return HttpResponse::Ok()
                .content_type("text/html; charset=utf-8")
                .body(
                    EditTemplate {
                        pasta,
                        content: &pasta.content,
                        args: &ARGS,
                        path: "edit",
                        status: "",
                    }
                    .render()
                    .unwrap(),
                );
        }
    }

    HttpResponse::Ok()
        .content_type("text/html; charset=utf-8")
        .body(ErrorTemplate { args: &ARGS }.render().unwrap())
}

#[get("/edit/{id}/{status}")]
pub async fn get_edit_with_status(
    data: web::Data<AppState>,
    param: web::Path<(String, String)>,
) -> HttpResponse {
    let mut pastas = data.lock_pastas();

    let (id, status) = param.into_inner();

    let intern_id = slug_to_id(&id);

    remove_expired(&mut pastas);

    for pasta in pastas.iter() {
        if Some(pasta.id) == intern_id {
            if !pasta.editable {
                return HttpResponse::Found()
                    .append_header(("Location", format!("{}/", ARGS.public_path_as_str())))
                    .finish();
            }

            if pasta.encrypt_server {
                return HttpResponse::Found()
                    .append_header((
                        "Location",
                        format!("{}/auth_edit_private/{}", ARGS.public_path_as_str(), pasta.id_as_animals()),
                    ))
                    .finish();
            }

            return HttpResponse::Ok()
                .content_type("text/html; charset=utf-8")
                .body(
                    EditTemplate {
                        pasta,
                        content: &pasta.content,
                        args: &ARGS,
                        path: "edit",
                        status: &status,
                    }
                    .render()
                    .unwrap(),
                );
        }
    }

    HttpResponse::Ok()
        .content_type("text/html; charset=utf-8")
        .body(ErrorTemplate { args: &ARGS }.render().unwrap())
}

#[post("/edit_private/{id}")]
pub async fn post_edit_private(
    data: web::Data<AppState>,
    id: web::Path<String>,
    mut payload: Multipart,
) -> Result<HttpResponse, Error> {
    let id = slug_to_id(&id);

    let mut password = String::from("");

    while let Some(mut field) = payload.try_next().await? {
        if field.name() == Some("password") {
            password = text_field(&mut field).await?;
        }
    }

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

    if found && is_server_editable(&pastas[index]) {
        if !pastas[index].verify_password(&password) {
            return Ok(incorrect_private_password(&pastas[index]));
        }
        // serve pasta in template
        let readable = pastas[index].readable(&password);
        return Ok(HttpResponse::Ok()
            .content_type("text/html; charset=utf-8")
            .body(
                EditTemplate {
                    pasta: &readable,
                    content: &readable.content,
                    args: &ARGS,
                    path: "submit_edit_private",
                    status: "",
                }
                .render()
                .unwrap(),
            ));
    }
    Ok(HttpResponse::Ok()
        .content_type("text/html; charset=utf-8")
        .body(ErrorTemplate { args: &ARGS }.render().unwrap()))
}

#[post("/submit_edit_private/{id}")]
pub async fn post_submit_edit_private(
    data: web::Data<AppState>,
    id: web::Path<String>,
    mut payload: Multipart,
) -> Result<HttpResponse, Error> {
    let id = slug_to_id(&id);

    let mut password = String::from("");
    let mut new_content = String::from("");

    while let Some(mut field) = payload.try_next().await? {
        if field.name() == Some("content") {
            new_content = text_field(&mut field).await?;
        }
        if field.name() == Some("password") {
            password = text_field(&mut field).await?;
        }
    }

    // derived before locking the list: it takes long
    let new_key = data
        .check_password_unlocked(id, &password)
        .then(|| Key::new(&password));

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

    if found && is_server_editable(&pastas[index]) {
        if !pastas[index].verify_password(&password) {
            return Ok(incorrect_edit_password(
                &pastas[index],
                &new_content,
                "submit_edit_private",
            ));
        }
        let key = new_key.unwrap_or_else(|| Key::new(&password));
        pastas[index].content = key.encrypt_text(&new_content);
        // keeps the paste openable when it has no content left
        pastas[index].encrypted_key = Some(key.encrypt_text(&pastas[index].id.to_string()));
        // save pasta in database
        update(Some(&pastas), Some(&pastas[index]));

        return Ok(HttpResponse::Found()
            .append_header((
                "Location",
                format!("{}/auth/{}/success", ARGS.public_path_as_str(), pastas[index].id_as_animals()),
            ))
            .finish());
    }
    Ok(HttpResponse::Ok()
        .content_type("text/html; charset=utf-8")
        .body(ErrorTemplate { args: &ARGS }.render().unwrap()))
}

#[post("/edit/{id}")]
pub async fn post_edit(
    data: web::Data<AppState>,
    id: web::Path<String>,
    mut payload: Multipart,
) -> Result<HttpResponse, Error> {
    let id = slug_to_id(&id);

    let mut new_content = String::from("");
    let mut password = String::from("");

    while let Some(mut field) = payload.try_next().await? {
        if field.name() == Some("content") {
            new_content = text_field(&mut field).await?;
        }
        if field.name() == Some("password") {
            password = text_field(&mut field).await?;
        }
    }

    let new_key = data
        .check_password_unlocked(id, &password)
        .then(|| Key::new(&password));

    let mut pastas = data.lock_pastas();

    remove_expired(&mut pastas);

    let editable = pastas
        .iter()
        .position(|pasta| Some(pasta.id) == id && pasta.editable && !pasta.encrypt_client);
    if let Some(i) = editable {
        if (pastas[i].readonly || pastas[i].encrypt_server) && !pastas[i].verify_password(&password)
        {
            return Ok(incorrect_edit_password(&pastas[i], &new_content, "edit"));
        }
        pastas[i].content = if pastas[i].encrypt_server {
            new_key
                .unwrap_or_else(|| Key::new(&password))
                .encrypt_text(&new_content)
        } else {
            new_content
        };
        // save pasta in database
        update(Some(&pastas), Some(&pastas[i]));

        return Ok(HttpResponse::Found()
            .append_header((
                "Location",
                format!("{}/upload/{}", ARGS.public_path_as_str(), pastas[i].id_as_animals()),
            ))
            .finish());
    }

    Ok(HttpResponse::Ok()
        .content_type("text/html; charset=utf-8")
        .body(ErrorTemplate { args: &ARGS }.render().unwrap()))
}

/// Server-encrypted pastes whose owner can change them with their password.
fn is_server_editable(pasta: &Pasta) -> bool {
    pasta.editable && pasta.encrypt_server && !pasta.encrypt_client
}

fn incorrect_edit_password(pasta: &Pasta, content: &str, path: &str) -> HttpResponse {
    HttpResponse::Forbidden()
        .content_type("text/html; charset=utf-8")
        .body(
            EditTemplate {
                pasta,
                content,
                args: &ARGS,
                path,
                status: "incorrect",
            }
            .render()
            .unwrap(),
        )
}

fn incorrect_private_password(pasta: &Pasta) -> HttpResponse {
    HttpResponse::Found()
        .append_header((
            "Location",
            format!(
                "{}/auth_edit_private/{}/incorrect",
                ARGS.public_path_as_str(),
                pasta.id_as_animals()
            ),
        ))
        .finish()
}
