use crate::pasta::{id_to_slug, Pasta, PastaFile};
use crate::util::crypto::Key;
use crate::util::db::insert;
use crate::util::multipart::text_field;
use crate::util::uploads::{is_in_progress, UploadInProgress};
use crate::util::view_grants::{self, is_being_viewed, Purpose};
use crate::util::misc::text_pasta_type;
use crate::args::{Args, ARGS};
use crate::AppState;
use actix_multipart::Multipart;
use actix_web::error::ErrorBadRequest;
use actix_web::{get, web, Error, HttpResponse, Responder};
use askama::Template;
use bytesize::ByteSize;
use futures::TryStreamExt;
use log::warn;
use rand::Rng;
use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Template)]
#[template(path = "index.html")]
struct IndexTemplate<'a> {
    args: &'a Args,
    status: String,
    default_privacy_value: String,
    max_expiry_index: usize,
}

#[get("/")]
pub async fn index() -> impl Responder {
    HttpResponse::Ok().content_type("text/html; charset=utf-8").body(
        IndexTemplate {
            args: &ARGS,
            status: String::from(""),
            default_privacy_value: ARGS.default_privacy.as_ref().map_or_else(|| String::from("public"), |s| s.clone()),
            max_expiry_index: ARGS.max_expiry_index(),
        }
        .render()
        .unwrap(),
    )
}

#[get("/{status}")]
pub async fn index_with_status(param: web::Path<String>) -> HttpResponse {
    let status = param.into_inner();

    return HttpResponse::Ok().content_type("text/html; charset=utf-8").body(
        IndexTemplate {
            args: &ARGS,
            status,
            default_privacy_value: ARGS.default_privacy.as_ref().map_or_else(|| String::from("public"), |s| s.clone()),
            max_expiry_index: ARGS.max_expiry_index(),
        }
        .render()
        .unwrap(),
    );
}

const EXPIRATION_OPTIONS: &[&str] = &[
    "1min",
    "10min",
    "1hour",
    "24hour",
    "3days",
    "1week",
    "1month",
    "6months",
    "1year",
    "2years",
    "4years",
    "8years",
    "16years",
    "never",
];

pub fn expiration_to_timestamp(expiration: &str, timenow: i64) -> i64 {
    match expiration {
        "1min" => timenow + 60,
        "10min" => timenow + 60 * 10,
        "1hour" => timenow + 60 * 60,
        "24hour" => timenow + 60 * 60 * 24,
        "3days" => timenow + 60 * 60 * 24 * 3,
        "1week" => timenow + 60 * 60 * 24 * 7,
        "1month" => timenow + 60 * 60 * 24 * 30,
        "6months" => timenow + 60 * 60 * 24 * 30 * 6,
        "1year" => timenow + 60 * 60 * 24 * 365,
        "2years" => timenow + 60 * 60 * 24 * 365 * 2,
        "4years" => timenow + 60 * 60 * 24 * 365 * 4,
        "8years" => timenow + 60 * 60 * 24 * 365 * 8,
        "16years" => timenow + 60 * 60 * 24 * 365 * 16,
        "never" => {
            if ARGS.eternal_pasta {
                0
            } else {
                timenow + 60 * 60 * 24 * 7
            }
        }
        _ => {
            log::error!("{}", "Unexpected expiration time!");
            timenow + 60 * 60 * 24 * 7
        }
    }
}

pub fn is_valid_expiration(expiration: &str, max_expiry: &str, eternal_pasta: bool) -> bool {
    // "never" is gated by the eternal_pasta flag, not by max_expiry, which
    // only bounds the finite durations
    if expiration == "never" {
        return eternal_pasta;
    }
    let max_index = EXPIRATION_OPTIONS.iter().position(|&x| x == max_expiry).unwrap_or(5);
    let current_index = EXPIRATION_OPTIONS.iter().position(|&x| x == expiration).unwrap_or(0);
    current_index <= max_index
}

/// One animal name holds one of 64 values.
const BITS_PER_NAME: u32 = 6;
/// Ids are stored as signed 64-bit integers.
const MAX_ID_BITS: u32 = 60;
/// After this many taken ids in a row, addresses are getting crowded.
const TRIES_PER_LENGTH: usize = 32;

/// Picks an id nobody uses and claims it for this upload. The paste list must
/// stay locked until the claim is made, so two uploads cannot get the same id.
/// The id gets longer than configured only when the shorter ones run out.
fn claim_new_id(pastas: &[Pasta]) -> (u64, UploadInProgress) {
    let mut bits = ARGS.id_length * BITS_PER_NAME;
    loop {
        for _ in 0..TRIES_PER_LENGTH {
            let id = rand::thread_rng().gen_range(0..1u64 << bits);
            let slug = id_to_slug(id);
            let taken = pastas.iter().any(|pasta| pasta.id == id)
                || is_in_progress(&slug)
                || is_being_viewed(&slug);
            if !taken {
                return (id, UploadInProgress::start(slug));
            }
        }
        bits = (bits + BITS_PER_NAME).min(MAX_ID_BITS);
    }
}

pub async fn create(
    data: web::Data<AppState>,
    mut payload: Multipart,
) -> Result<HttpResponse, Error> {
    let timenow: i64 = match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(n) => n.as_secs(),
        Err(_) => {
            log::error!("SystemTime before UNIX EPOCH!");
            0
        }
    } as i64;

    // the claim is held until the paste is stored, so that no other upload takes
    // the id and the sweep keeps its attachments
    let (id, _upload) = claim_new_id(&data.lock_pastas());

    let mut new_pasta = Pasta {
        id,
        content: String::from(""),
        file: None,
        extension: String::from(""),
        private: false,
        readonly: false,
        editable: ARGS.editable,
        encrypt_server: false,
        encrypted_key: Some(String::from("")),
        encrypt_client: false,
        created: timenow,
        read_count: 0,
        burn_after_reads: 0,
        last_read: timenow,
        pasta_type: String::from(""),
        expiration: expiration_to_timestamp(&ARGS.default_expiry, timenow),
        attachments: None,
    };

    let mut random_key: String = String::from("");
    let mut plain_key: String = String::from("");
    let mut uploader_password = String::from("");

    while let Some(mut field) = payload.try_next().await? {
        let Some(field_name) = field.name() else {
            continue;
        };
        match field_name {
            "uploader_password" => {
                uploader_password = text_field(&mut field).await?;
                continue;
            }
            "random_key" => {
                random_key = text_field(&mut field).await?;
                continue;
            }
            "privacy" => {
                let privacy = text_field(&mut field).await?;
                new_pasta.private = !matches!(privacy.as_str(), "public" | "");
                new_pasta.readonly = privacy == "readonly" && ARGS.enable_readonly;
                new_pasta.encrypt_client = privacy == "secret";
                new_pasta.encrypt_server = matches!(privacy.as_str(), "private" | "secret");
            }
            "plain_key" => {
                plain_key = text_field(&mut field).await?;
                continue;
            }
            "encrypted_random_key" => {
                new_pasta.encrypted_key = Some(text_field(&mut field).await?);
                continue;
            }
            "expiration" => {
                let expiration_str = text_field(&mut field).await?;

                if !is_valid_expiration(&expiration_str, &ARGS.max_expiry, ARGS.eternal_pasta) {
                    return Err(ErrorBadRequest("Expiration exceeds maximum allowed"));
                }

                new_pasta.expiration = expiration_to_timestamp(&expiration_str, timenow);
                continue;
            }
            "burn_after" => {
                new_pasta.burn_after_reads = match text_field(&mut field).await?.as_str() {
                    "1" => 1,
                    "10" => 10,
                    "100" => 100,
                    "1000" => 1000,
                    "10000" => 10000,
                    "0" => 0,
                    _ => {
                        log::error!("{}", "Unexpected burn after value!");
                        0
                    }
                };
                continue;
            }
            "content" => {
                let content = text_field(&mut field).await?;
                if !content.is_empty() {
                    new_pasta.pasta_type = text_pasta_type(&content).to_string();
                    new_pasta.content = content;
                }
                continue;
            }
            "syntax_highlight" => {
                new_pasta.extension = text_field(&mut field).await?;
                continue;
            }
            "file" => {
                if ARGS.no_file_upload {
                    continue;
                }

                let path = field.content_disposition().and_then(|cd| cd.get_filename());

                let path = match path {
                    Some("") => continue,
                    Some(p) => p,
                    None => continue,
                };

                let mut file = match PastaFile::from_unsanitized(path) {
                    Ok(f) => f,
                    Err(e) => {
                        warn!("Unsafe file name: {e:?}");
                        continue;
                    }
                };

                if let Err(e) = std::fs::create_dir_all(format!(
                    "{}/attachments/{}",
                    ARGS.data_dir,
                    &new_pasta.id_as_animals()
                )) {
                    log::error!("Failed to create directory: {}", e);
                    return Err(actix_web::error::ErrorInternalServerError(
                        "Failed to create attachment directory",
                    ));
                }

                let filepath = format!(
                    "{}/attachments/{}/{}",
                    ARGS.data_dir,
                    &new_pasta.id_as_animals(),
                    &file.name()
                );

                let mut f = web::block(|| std::fs::File::create(filepath)).await??;
                let mut size = 0;
                while let Some(chunk) = field.try_next().await? {
                    size += chunk.len();
                    if (new_pasta.encrypt_server
                        && size > ARGS.max_file_size_encrypted_mb * 1024 * 1024)
                        || size > ARGS.max_file_size_unencrypted_mb * 1024 * 1024
                    {
                        return Err(ErrorBadRequest("File exceeded size limit."));
                    }
                    f = web::block(move || f.write_all(&chunk).map(|_| f)).await??;
                }

                file.size = ByteSize::b(size as u64);

                if new_pasta.file.is_none() {
                    new_pasta.file = Some(file);
                } else {
                    if new_pasta.attachments.is_none() {
                        new_pasta.attachments = Some(Vec::new());
                    }
                    new_pasta.attachments.as_mut().unwrap().push(file);
                }
                
                new_pasta.pasta_type = String::from("text");
            }
            field => {
                log::error!("Unexpected multipart field:  {}", field);
            }
        }
    }

    if ARGS.readonly && ARGS.uploader_password.is_some() {
        if uploader_password.trim() != ARGS.uploader_password.as_ref().unwrap().trim() {
            log::warn!("Uploader password mismatch. Input length: {}, Expected length: {}", uploader_password.trim().len(), ARGS.uploader_password.as_ref().unwrap().trim().len());
            return Ok(HttpResponse::Found()
                .append_header(("Location", format!("{}/incorrect", ARGS.public_path_as_str())))
                .finish());
        }
    }

    // secret pastes use this field for the browser's encrypted key
    let server_password = new_pasta.encrypt_server && !new_pasta.encrypt_client;
    let needs_verifier = plain_key != *"" && (new_pasta.readonly || server_password);
    let encrypts_contents = new_pasta.encrypt_server && !new_pasta.readonly;
    // one key derivation serves everything stored for this paste
    let key = (needs_verifier || encrypts_contents).then(|| {
        Key::new(if new_pasta.encrypt_client {
            &random_key
        } else {
            &plain_key
        })
    });

    if let Some(key) = key.as_ref().filter(|_| needs_verifier) {
        new_pasta.encrypted_key = Some(key.encrypt_text(&id.to_string()));
    }

    if let Some(key) = key.as_ref().filter(|_| encrypts_contents) {
        new_pasta.content = key.encrypt_text(&new_pasta.content);

        let mut files_to_encrypt: Vec<&PastaFile> = Vec::new();
        if let Some(file) = &new_pasta.file {
            files_to_encrypt.push(file);
        }
        if let Some(attachments) = &new_pasta.attachments {
            for attachment in attachments {
                files_to_encrypt.push(attachment);
            }
        }

        for file in files_to_encrypt {
             let filepath = format!(
                "{}/attachments/{}/{}",
                ARGS.data_dir,
                &new_pasta.id_as_animals(),
                &file.name()
            );
            key.encrypt_file(&filepath).expect("Failed to encrypt file");
        }
    }

    let encrypt_server = new_pasta.encrypt_server;

    // lets the uploader look at an unencrypted paste without using up a read
    let owner_cookie = (!encrypt_server).then(|| view_grants::issue(Purpose::Owner, &new_pasta));

    {
        let mut pastas = data.lock_pastas();
        pastas.push(new_pasta);

        for (_, pasta) in pastas.iter().enumerate() {
            if pasta.id == id {
                insert(Some(&pastas), Some(pasta));
            }
        }
    }

    let slug = id_to_slug(id);

    match owner_cookie {
        None => Ok(HttpResponse::Found()
            .append_header(("Location", format!("{}/auth/{}/success", ARGS.public_path_as_str(), slug)))
            .finish()),
        Some(cookie) => Ok(HttpResponse::Found()
            .append_header((
                "Location",
                format!("{}/upload/{}", ARGS.public_path_as_str(), slug),
            ))
            .cookie(cookie)
            .finish()),
    }
}
