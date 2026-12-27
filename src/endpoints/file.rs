use std::fs;
use std::path::PathBuf;

use crate::args::ARGS;
use crate::pasta::slug_to_id;
use crate::util::auth;
use crate::util::crypto::decrypt_bytes;
use crate::util::misc::remove_expired;
use crate::util::view_grants::FileSource;
use crate::AppState;
use actix_multipart::Multipart;
use actix_web::error::ErrorInternalServerError;
use actix_web::http::header;
use actix_web::{get, post, web, Error, HttpRequest, HttpResponse};

use std::collections::HashMap;

#[post("/secure_file/{id}")]
pub async fn post_secure_file(
    request: HttpRequest,
    data: web::Data<AppState>,
    id: web::Path<String>,
    payload: Multipart,
    query: web::Query<HashMap<String, String>>,
) -> Result<HttpResponse, Error> {
    // read the whole request first: a slow client must not hold the paste lock
    let password = auth::password_from_multipart(payload).await?;

    data.check_password_unlocked(slug_to_id(&id), &password);

    // get access to the pasta collection
    let mut pastas = data.lock_pastas();

    // remove expired pastas (including this one if needed)
    remove_expired(&mut pastas);

    let Some(source) = FileSource::find(&request, &pastas, &id) else {
        return Ok(HttpResponse::NotFound().finish());
    };
    let pasta = source.pasta(&pastas);

    if !pasta.verify_password(&password) {
        return Ok(HttpResponse::Found()
            .append_header((
                "Location",
                format!("{}/auth_file/{}/incorrect", ARGS.public_path_as_str(), pasta.id_as_animals()),
            ))
            .finish());
    }

    let Some(filename) = pasta
        .file_named(query.get("fname").map(String::as_str))
        .map(|file| file.name().to_string())
    else {
        return Ok(HttpResponse::NotFound().finish());
    };
    let Ok(encrypted_data) = fs::read(pasta.encrypted_file_path(&filename)) else {
        return Ok(HttpResponse::NotFound().finish());
    };

    // Not compatible with NamedFile from actix_files (it needs a File
    // to work therefore secure files do not support streaming
    let decrypted_data =
        decrypt_bytes(&encrypted_data, &password).map_err(ErrorInternalServerError)?;
    source.count_read(&mut pastas);

    // Set the content type based on the file extension
    let content_type = mime_guess::from_path(&filename)
        .first_or_octet_stream()
        .to_string();

    // TODO: make streaming <21-10-24, dvdsk>
    Ok(HttpResponse::Ok()
        .content_type(content_type)
        .append_header((
            "Content-Disposition",
            format!("attachment; filename=\"{}\"", filename),
        ))
        .body(decrypted_data))
}

#[get("/file/{id}")]
pub async fn get_file(
    request: HttpRequest,
    id: web::Path<String>,
    data: web::Data<AppState>,
    query: web::Query<HashMap<String, String>>,
) -> Result<HttpResponse, Error> {
    // get access to the pasta collection
    let mut pastas = data.lock_pastas();

    // remove expired pastas (including this one if needed)
    remove_expired(&mut pastas);

    let Some(source) = FileSource::find(&request, &pastas, &id) else {
        return Ok(HttpResponse::NotFound().finish());
    };
    let pasta = source.pasta(&pastas);

    let Some(pasta_file) = pasta.file_named(query.get("fname").map(String::as_str)) else {
        return Ok(HttpResponse::NotFound().finish());
    };
    let filename = pasta_file.name().to_string();
    let preview = query.get("preview").is_some_and(|value| value == "true");
    let disposition = if preview && pasta_file.safe_to_show_inline() {
        header::DispositionType::Inline
    } else {
        header::DispositionType::Attachment
    };

    if pasta.encrypt_server {
        return Ok(HttpResponse::Found()
            .append_header((
                "Location",
                format!("{}/auth_file/{}", ARGS.public_path_as_str(), pasta.id_as_animals()),
            ))
            .finish());
    }

    // Construct the path to the file
    let file_path = PathBuf::from(format!(
        "{}/attachments/{}/{}",
        ARGS.data_dir,
        pasta.id_as_animals(),
        filename
    ));

    // This will stream the file and set the content type based on the
    // file path
    let file_reponse = actix_files::NamedFile::open(file_path)?;
    source.count_read(&mut pastas);

    let file_reponse = file_reponse.set_content_disposition(header::ContentDisposition {
        disposition,
        parameters: vec![header::DispositionParam::Filename(filename)],
    });
    // This takes care of streaming/seeking using the Range
    // header in the request.
    Ok(file_reponse.into_response(&request))
}
