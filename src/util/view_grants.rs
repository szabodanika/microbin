//! Short-lived random cookies the server hands out to skip counting a read, and
//! to keep serving the files of a page whose view used up a burn-after paste.
//! They live in memory only.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use actix_web::cookie::{time, Cookie};
use actix_web::HttpRequest;
use lazy_static::lazy_static;
use rand::distributions::{Alphanumeric, DistString};

use crate::pasta::{slug_to_id, Pasta};
use crate::util::db::update;
use crate::util::misc::unix_now;

/// Long enough to start the downloads a page links to.
const VIEWER_LIFETIME: Duration = Duration::from_secs(5 * 60);
/// Long enough to follow the redirect after uploading.
const OWNER_LIFETIME: Duration = Duration::from_secs(15);
const TOKEN_LENGTH: usize = 32;
const OWNER_COOKIE: &str = "owner_token";
const VIEWER_COOKIE_PREFIX: &str = "view_token_";

#[derive(Clone, Copy, PartialEq)]
pub enum Purpose {
    /// The uploader looking at what they just created.
    Owner,
    /// Whoever was shown the paste page, fetching the files on it.
    Viewer,
}

impl Purpose {
    fn cookie_name(self, slug: &str) -> String {
        match self {
            Purpose::Owner => OWNER_COOKIE.to_string(),
            Purpose::Viewer => format!("{VIEWER_COOKIE_PREFIX}{slug}"),
        }
    }

    fn lifetime(self) -> Duration {
        match self {
            Purpose::Owner => OWNER_LIFETIME,
            Purpose::Viewer => VIEWER_LIFETIME,
        }
    }
}

struct Grant {
    purpose: Purpose,
    /// The paste as it was, so it can still be served once it is burned.
    pasta: Pasta,
    expires: Instant,
}

lazy_static! {
    static ref GRANTS: Mutex<HashMap<String, Grant>> = Mutex::new(HashMap::new());
}

/// The grants still valid; expired ones are dropped on the way.
fn live_grants() -> MutexGuard<'static, HashMap<String, Grant>> {
    let mut grants = GRANTS.lock().unwrap_or_else(PoisonError::into_inner);
    let now = Instant::now();
    grants.retain(|_, grant| grant.expires > now);
    grants
}

/// Creates a grant for `pasta` and returns the cookie that redeems it.
pub fn issue(purpose: Purpose, pasta: &Pasta) -> Cookie<'static> {
    let token = Alphanumeric.sample_string(&mut rand::thread_rng(), TOKEN_LENGTH);
    let cookie = Cookie::build(purpose.cookie_name(&pasta.id_as_animals()), token.clone())
        .path("/")
        .http_only(true)
        .max_age(time::Duration::seconds(purpose.lifetime().as_secs() as i64))
        .finish();
    live_grants().insert(
        token,
        Grant {
            purpose,
            pasta: pasta.clone(),
            expires: Instant::now() + purpose.lifetime(),
        },
    );
    cookie
}

/// The paste the request's cookie grants access to, if it has a valid one.
pub fn redeem(request: &HttpRequest, purpose: Purpose, slug: &str) -> Option<Pasta> {
    let token = request.cookie(&purpose.cookie_name(slug))?;
    live_grants()
        .get(token.value())
        .filter(|grant| grant.purpose == purpose && grant.pasta.id_as_animals() == slug)
        .map(|grant| grant.pasta.clone())
}

/// Whether someone may still fetch the files of the paste addressed by `slug`.
pub fn is_being_viewed(slug: &str) -> bool {
    live_grants()
        .values()
        .any(|grant| grant.purpose == Purpose::Viewer && grant.pasta.id_as_animals() == slug)
}

/// Where a file route takes its paste from.
pub enum FileSource {
    /// The page view that already counted this read.
    Viewed(Box<Pasta>),
    /// The stored paste at this index; serving a file counts as a read.
    Stored(usize),
}

impl FileSource {
    pub fn find(request: &HttpRequest, pastas: &[Pasta], slug: &str) -> Option<FileSource> {
        if let Some(pasta) = redeem(request, Purpose::Viewer, slug) {
            return Some(FileSource::Viewed(Box::new(pasta)));
        }
        let id = slug_to_id(slug)?;
        pastas
            .iter()
            .position(|pasta| pasta.id == id)
            .map(FileSource::Stored)
    }

    pub fn pasta<'a>(&'a self, pastas: &'a [Pasta]) -> &'a Pasta {
        match self {
            FileSource::Viewed(pasta) => pasta,
            FileSource::Stored(index) => &pastas[*index],
        }
    }

    /// Call when a file of the paste is about to be sent.
    pub fn count_read(&self, pastas: &mut Vec<Pasta>) {
        if let FileSource::Stored(index) = *self {
            if pastas[index].burn_after_reads > 0 {
                pastas[index].read_count += 1;
                pastas[index].last_read = unix_now();
                update(Some(pastas), Some(&pastas[index]));
            }
        }
    }
}
