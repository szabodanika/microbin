extern crate core;

use crate::args::ARGS;
use crate::endpoints::{
    admin, archive, auth_admin, auth_upload, create, edit, errors, file, guide, list,
    pasta as pasta_endpoint, qr, remove, static_resources,
};
use crate::pasta::Pasta;
use crate::util::db::read_all;
use crate::util::rate_limit::limit_password_guesses;
use crate::util::telemetry::start_telemetry_thread;
use actix_web::http::header;
use actix_web::middleware::Condition;
use actix_web::{middleware, web, App, HttpServer};
use actix_web_httpauth::middleware::HttpAuthentication;
use chrono::Local;
use env_logger::Builder;
use log::LevelFilter;
use std::fs;
use std::io::Write;
use std::sync::{Mutex, MutexGuard, PoisonError};

pub mod args;
pub mod pasta;

pub mod util {
    pub mod animalnumbers;
    pub mod auth;
    pub mod crypto;
    pub mod db;
    pub mod db_json;
    #[cfg(feature = "default")]
    pub mod db_sqlite;
    pub mod hashids;
    pub mod misc;
    pub mod multipart;
    pub mod rate_limit;
    pub mod syntaxhighlighter;
    pub mod telemetry;
    pub mod uploads;
    pub mod version;
    pub mod view_grants;
    pub mod http_client;
}

pub mod endpoints {
    pub mod admin;
    pub mod archive;
    pub mod auth_admin;
    pub mod auth_upload;
    pub mod create;
    pub mod edit;
    pub mod errors;
    pub mod file;
    pub mod guide;
    pub mod list;
    pub mod pasta;
    pub mod qr;
    pub mod remove;
    pub mod static_resources;
}

pub struct AppState {
    pub pastas: Mutex<Vec<Pasta>>,
}

impl AppState {
    /// The paste list. A request that panicked while holding the lock must not
    /// take every later request down with it, so poisoning is ignored.
    pub fn lock_pastas(&self) -> MutexGuard<'_, Vec<Pasta>> {
        self.pastas.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether `password` fits the paste `id`, checked without holding the list.
    /// Deriving the key takes long; handlers call this first, so that their own
    /// check under the lock finds the key already derived.
    pub fn check_password_unlocked(&self, id: Option<u64>, password: &str) -> bool {
        let pasta = self.lock_pastas().iter().find(|p| Some(p.id) == id).cloned();
        pasta.is_some_and(|pasta| pasta.verify_password(password))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_list_stays_usable_after_a_panic_holding_the_lock() {
        let state = AppState {
            pastas: Mutex::new(Vec::new()),
        };
        let panicked = std::panic::catch_unwind(|| {
            let _pastas = state.lock_pastas();
            panic!("request handler panic");
        });

        assert!(panicked.is_err() && state.pastas.is_poisoned());
        assert!(state.lock_pastas().is_empty());
    }
}

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    Builder::new()
        .format(|buf, record| {
            writeln!(
                buf,
                "{} [{}] - {}",
                Local::now().format("%Y-%m-%dT%H:%M:%S"),
                record.level(),
                record.args()
            )
        })
        .filter(None, LevelFilter::Info)
        .init();

    log::info!(
        "MicroBin starting on http://{}:{}",
        ARGS.bind.to_string(),
        ARGS.port.to_string()
    );

    if !ARGS.admin_enabled() {
        log::warn!(
            "Admin access is off. Set MICROBIN_ADMIN_PASSWORD to a password of your own to use it."
        );
    }

    match fs::create_dir_all(format!("{}/public", ARGS.data_dir)) {
        Ok(dir) => dir,
        Err(error) => {
            log::error!(
                "Couldn't create data directory {}/attachments/: {:?}",
                ARGS.data_dir,
                error
            );
            panic!(
                "Couldn't create data directory {}/attachments/: {:?}",
                ARGS.data_dir, error
            );
        }
    };

    let data = web::Data::new(AppState {
        pastas: Mutex::new(read_all()),
    });

    if !ARGS.disable_telemetry {
        start_telemetry_thread();
    }

    HttpServer::new(move || {
        App::new()
            .app_data(data.clone())
            // inside NormalizePath, so that it sees the path as routed
            .wrap(middleware::from_fn(limit_password_guesses))
            .wrap(middleware::NormalizePath::trim())
            // browsers must not guess an upload into something that runs
            .wrap(middleware::DefaultHeaders::new().add((header::X_CONTENT_TYPE_OPTIONS, "nosniff")))
            .wrap(
                middleware::Logger::new(r#"%{r}a "%r" %s %b "%{Referer}i" "%{User-Agent}i" %T"#)
            // `%{r}a` is actix's built‑in "real ip" token, which uses
            // ConnectionInfo::realip_remote_addr(). it picks up headers like
            // X-Real-IP / X-Forwarded-For when the framework is behind a proxy.
            )
            // Conditional / Public Services
            .service(pasta_endpoint::getpasta)
            .service(pasta_endpoint::postpasta)
            .service(pasta_endpoint::getshortpasta)
            .service(pasta_endpoint::postshortpasta)
            .service(pasta_endpoint::getrawpasta)
            .service(pasta_endpoint::postrawpasta)
            .service(pasta_endpoint::redirecturl)
            .service(pasta_endpoint::shortredirecturl)
            .service(qr::getqr)
            .service(file::get_file)
            .service(archive::get_archive)
            .service(file::post_secure_file)
            .service(static_resources::static_resources_favicon)
            .service(static_resources::static_resources_sitemap)
            .service(static_resources::static_resources_robots)
            .service(static_resources::static_resources)
            .service(guide::guide)
            .service(auth_upload::auth_file_with_status)
            .service(auth_upload::auth_upload_with_status)
            .service(auth_upload::auth_raw_pasta_with_status)
            .service(auth_upload::auth_edit_private_with_status)
            .service(auth_upload::auth_remove_private_with_status)
            .service(auth_upload::auth_file)
            .service(auth_upload::auth_upload)
            .service(auth_upload::auth_raw_pasta)
            .service(auth_upload::auth_edit_private)
            .service(auth_upload::auth_remove_private)
            // Protected Services (Require Login)
            .service(
                web::scope("")
                    .wrap(Condition::new(
                        ARGS.auth_basic_username.is_some()
                            && ARGS.auth_basic_username.as_ref().unwrap().trim() != "",
                        HttpAuthentication::basic(util::auth::auth_validator),
                    ))
                    .service(create::index)
                    .service(auth_admin::auth_admin)
                    .service(auth_admin::auth_admin)
                    .service(auth_admin::auth_admin_with_status)
                    .service(edit::get_edit)
                    .service(edit::get_edit_with_status)
                    .service(edit::post_edit)
                    .service(edit::post_edit_private)
                    .service(edit::post_submit_edit_private)
                    .service(admin::get_admin)
                    .service(admin::post_admin)
                    .service(remove::remove)
                    .service(remove::post_remove)
                    .service(list::list)
                    .service(web::resource("/upload").route(web::post().to(create::create)))
                    .service(create::index_with_status)
            )
            .default_service(web::route().to(errors::not_found))
    })
    .bind((ARGS.bind, ARGS.port))?
    .workers(ARGS.threads as usize)
    .run()
    .await
}
