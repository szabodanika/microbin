use actix_multipart::Multipart;
use actix_web::dev::ServiceRequest;
use actix_web::web::Bytes;
use actix_web::Error;
use actix_web_httpauth::extractors::basic::{self, BasicAuth};
use actix_web_httpauth::extractors::AuthenticationError;
use futures::TryStreamExt;

use crate::args::ARGS;

pub async fn auth_validator(
    req: ServiceRequest,
    creds: BasicAuth,
) -> Result<ServiceRequest, (Error, ServiceRequest)> {
    match (
        ARGS.auth_basic_username.as_ref(),
        ARGS.auth_basic_password.as_ref(),
        creds.password(),
    ) {
        (Some(conf_user), Some(conf_pwd), Some(cred_pwd))
            if creds.user_id() == **conf_user && **conf_pwd == cred_pwd =>
        {
            Ok(req)
        }
        // Answer a wrong login with a 401 Basic challenge, not a 400. Browsers only
        // forget cached credentials and ask again on a 401; with a 400 they keep
        // resending the stale login, so every page (and every upload, which the
        // server rejects before reading its body) fails with no way to recover.
        _ => {
            let config = req.app_data::<basic::Config>().cloned().unwrap_or_default();
            Err((AuthenticationError::from(config).into(), req))
        }
    }
}

pub async fn password_from_multipart(mut payload: Multipart) -> Result<String, Error> {
    let mut password = String::new();

    while let Some(mut field) = payload.try_next().await? {
        if field.name() == Some("password") {
            let password_bytes = field.bytes(1024).await.unwrap_or(Ok(Bytes::new()))?;
            password = String::from_utf8_lossy(&password_bytes).to_string();
        }
    }
    Ok(password)
}
