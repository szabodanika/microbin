use actix_multipart::Multipart;
use actix_web::body::{BoxBody, MessageBody};
use actix_web::cookie::{time::Duration, Cookie, SameSite};
use actix_web::dev::{ServiceRequest, ServiceResponse};
use actix_web::http::header::{self, Header};
use actix_web::middleware::Next;
use actix_web::web::Bytes;
use actix_web::{Error, HttpResponse};
use actix_web_httpauth::headers::authorization::{Authorization, Basic};
use futures::TryStreamExt;
use rand::RngCore;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::args::ARGS;

/// Cookie issued after a successful basic-auth login.
///
/// Browsers do not attach a cached Basic login to a request up front: they send it
/// only after a 401 challenge, and they cannot replay a large XHR/fetch upload body
/// after that challenge. Large uploads therefore stalled at a few hundred KB even
/// though the page itself loaded fine. A session cookie is sent with every same-site
/// request, including the upload, so the protected scope accepts either.
pub const SESSION_COOKIE: &str = "microbin_session";
const SESSION_TTL_SECS: u64 = 7 * 24 * 60 * 60;
const REALM: &str = "MicroBin";

/// token -> expiry (unix seconds). In memory on purpose: a restart simply means the
/// browser answers one more basic-auth challenge and gets a new cookie.
static SESSIONS: Mutex<BTreeMap<String, u64>> = Mutex::new(BTreeMap::new());

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn basic_auth_enabled() -> bool {
    ARGS.auth_basic_username
        .as_ref()
        .is_some_and(|u| !u.trim().is_empty())
}

fn credentials_ok(req: &ServiceRequest) -> bool {
    let Ok(auth) = Authorization::<Basic>::parse(req) else {
        return false;
    };
    let creds = auth.as_ref();
    match (
        ARGS.auth_basic_username.as_ref(),
        ARGS.auth_basic_password.as_ref(),
        creds.password(),
    ) {
        (Some(user), Some(pwd), Some(given)) => {
            creds.user_id() == user.as_str() && pwd.as_str() == given
        }
        _ => false,
    }
}

/// True if `token` is a live session. Also drops expired sessions.
pub fn is_valid_session(token: &str) -> bool {
    let mut sessions = SESSIONS.lock().unwrap();
    let t = now();
    sessions.retain(|_, expiry| *expiry > t);
    sessions.contains_key(token)
}

fn new_session_cookie() -> Cookie<'static> {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    SESSIONS
        .lock()
        .unwrap()
        .insert(token.clone(), now() + SESSION_TTL_SECS);

    Cookie::build(SESSION_COOKIE, token)
        .path("/")
        .http_only(true)
        // Strict keeps the cookie off cross-site requests, so it adds no CSRF surface.
        .same_site(SameSite::Strict)
        .secure(ARGS.public_path_as_str().starts_with("https://"))
        .max_age(Duration::seconds(SESSION_TTL_SECS as i64))
        .finish()
}

/// Guards the protected scope when basic auth is configured. Accepts a valid session
/// cookie or a correct basic-auth login (which also gets a session cookie). Anything
/// else gets a 401 Basic challenge: a wrong login used to get a 400, and browsers only
/// drop a cached login and ask again on a 401.
pub async fn require_login(
    req: ServiceRequest,
    next: Next<impl MessageBody + 'static>,
) -> Result<ServiceResponse<BoxBody>, Error> {
    if !basic_auth_enabled() {
        return Ok(next.call(req).await?.map_into_boxed_body());
    }

    if req
        .cookie(SESSION_COOKIE)
        .is_some_and(|c| is_valid_session(c.value()))
    {
        return Ok(next.call(req).await?.map_into_boxed_body());
    }

    if credentials_ok(&req) {
        let mut res = next.call(req).await?;
        res.response_mut().add_cookie(&new_session_cookie())?;
        return Ok(res.map_into_boxed_body());
    }

    let challenge = HttpResponse::Unauthorized()
        .insert_header((header::WWW_AUTHENTICATE, format!("Basic realm=\"{REALM}\"")))
        .finish();
    Ok(req.into_response(challenge))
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
