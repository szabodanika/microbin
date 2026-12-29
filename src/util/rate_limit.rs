//! Limits password guessing: after too many wrong passwords from one address,
//! that address cannot try any password until the failures are old enough.
//!
//! The address is that of the connection. Forwarding headers are not trusted,
//! so behind a reverse proxy all visitors share one allowance.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use actix_web::body::{BoxBody, MessageBody};
use actix_web::dev::{ServiceRequest, ServiceResponse};
use actix_web::http::{header, Method, StatusCode};
use actix_web::middleware::Next;
use actix_web::{Error, HttpResponse};
use lazy_static::lazy_static;

use crate::args::ARGS;

const MAX_FAILURES: usize = 10;
const FAILURE_WINDOW: Duration = Duration::from_secs(60);
/// Redirect-based wrong-password answers point to a path ending in this.
const WRONG_PASSWORD_SUFFIX: &str = "/incorrect";
const UPLOAD_PATH: &str = "/upload";

#[derive(Default)]
struct Client {
    failures: Vec<Instant>,
    /// Attempts still being checked. They count, or parallel requests would
    /// all get in before the first failure is recorded.
    pending: usize,
}

lazy_static! {
    static ref CLIENTS: Mutex<HashMap<IpAddr, Client>> = Mutex::new(HashMap::new());
}

fn clients() -> MutexGuard<'static, HashMap<IpAddr, Client>> {
    CLIENTS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One admitted password attempt, pending until it is dropped.
struct Attempt(IpAddr);

impl Attempt {
    fn admit(address: IpAddr, now: Instant) -> Option<Attempt> {
        let mut clients = clients();
        clients.retain(|_, client| {
            client
                .failures
                .retain(|failure| now.duration_since(*failure) < FAILURE_WINDOW);
            client.pending > 0 || !client.failures.is_empty()
        });
        let client = clients.entry(address).or_default();
        if client.failures.len() + client.pending >= MAX_FAILURES {
            return None;
        }
        client.pending += 1;
        Some(Attempt(address))
    }

    fn failed(&self, now: Instant) {
        if let Some(client) = clients().get_mut(&self.0) {
            client.failures.push(now);
        }
    }
}

impl Drop for Attempt {
    fn drop(&mut self) {
        if let Some(client) = clients().get_mut(&self.0) {
            client.pending -= 1;
        }
    }
}

/// Every POST carries a password, except an upload to an instance without an
/// uploader password.
fn takes_password(request: &ServiceRequest) -> bool {
    let has_uploader_password = ARGS.readonly && ARGS.uploader_password.is_some();
    request.method() == Method::POST && (request.path() != UPLOAD_PATH || has_uploader_password)
}

pub async fn limit_password_guesses(
    request: ServiceRequest,
    next: Next<impl MessageBody + 'static>,
) -> Result<ServiceResponse<BoxBody>, Error> {
    if !takes_password(&request) {
        return Ok(next.call(request).await?.map_into_boxed_body());
    }
    // only a connection without an IP address, such as a unix socket, has none
    let address = request
        .peer_addr()
        .map_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED), |peer| peer.ip());
    let Some(attempt) = Attempt::admit(address, Instant::now()) else {
        let refusal = HttpResponse::TooManyRequests()
            .insert_header((header::RETRY_AFTER, FAILURE_WINDOW.as_secs()))
            .body("Too many wrong passwords. Try again later.");
        return Ok(request.into_response(refusal));
    };

    let response = next.call(request).await?;
    let wrong_password = response.status() == StatusCode::FORBIDDEN
        || response
            .headers()
            .get(header::LOCATION)
            .and_then(|location| location.to_str().ok())
            .is_some_and(|location| location.ends_with(WRONG_PASSWORD_SUFFIX));
    if wrong_password {
        attempt.failed(Instant::now());
    }
    Ok(response.map_into_boxed_body())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The list is shared by all tests, so each uses its own address.
    fn address(last: u8) -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(192, 0, 2, last))
    }

    fn fail(address: IpAddr, now: Instant) {
        Attempt::admit(address, now).expect("admitted").failed(now);
    }

    #[test]
    fn failures_block_the_address_until_they_are_old() {
        let start = Instant::now();
        for _ in 0..MAX_FAILURES {
            fail(address(1), start);
        }

        assert!(Attempt::admit(address(1), start).is_none());
        assert!(Attempt::admit(address(2), start).is_some(), "other address");
        assert!(Attempt::admit(address(1), start + FAILURE_WINDOW).is_some());
    }

    #[test]
    fn attempts_still_running_count_until_they_end() {
        let now = Instant::now();
        let running: Vec<Attempt> = (0..MAX_FAILURES)
            .map(|_| Attempt::admit(address(3), now).expect("admitted"))
            .collect();

        assert!(Attempt::admit(address(3), now).is_none());
        drop(running);
        assert!(Attempt::admit(address(3), now).is_some(), "successes are free");
    }
}
