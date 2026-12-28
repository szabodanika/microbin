//! Uploads that are still being received. Their attachment folders have no paste
//! yet, so the orphan sweep must be told to leave them alone.

use std::collections::HashSet;
use std::sync::{Mutex, MutexGuard, PoisonError};

use lazy_static::lazy_static;

lazy_static! {
    static ref IN_PROGRESS: Mutex<HashSet<String>> = Mutex::new(HashSet::new());
}

fn in_progress() -> MutexGuard<'static, HashSet<String>> {
    IN_PROGRESS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Marks the upload addressed by `slug` as in progress for as long as it lives,
/// however the request ends.
pub struct UploadInProgress(String);

impl UploadInProgress {
    pub fn start(slug: String) -> UploadInProgress {
        in_progress().insert(slug.clone());
        UploadInProgress(slug)
    }
}

impl Drop for UploadInProgress {
    fn drop(&mut self) {
        in_progress().remove(&self.0);
    }
}

pub fn is_in_progress(slug: &str) -> bool {
    in_progress().contains(slug)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_is_in_progress_only_while_its_guard_lives() {
        let slug = "uploads-test-slug";
        let upload = UploadInProgress::start(slug.to_string());
        assert!(is_in_progress(slug), "not marked while uploading");

        drop(upload);
        assert!(!is_in_progress(slug), "still marked after the upload ended");
    }
}
