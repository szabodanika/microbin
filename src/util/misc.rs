use crate::args::ARGS;
use linkify::{LinkFinder, LinkKind};
use qrcode_generator::QrCodeEcc;
use std::fs;

use std::time::{SystemTime, UNIX_EPOCH};

use crate::Pasta;

use super::db::delete;
use super::uploads::is_in_progress;
use super::view_grants::is_being_viewed;

pub fn unix_now() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(n) => n.as_secs() as i64,
        Err(_) => {
            log::error!("SystemTime before UNIX EPOCH!");
            0
        }
    }
}

pub fn remove_expired(pastas: &mut Vec<Pasta>) {
    // get current time - this will be needed to check which pastas have expired
    let timenow = unix_now();

    // the JSON database is rewritten from the list, so rows are deleted afterwards
    let mut removed_ids = Vec::new();

    pastas.retain(|p| {
        // keep if:
        //  expiration is `never` or not reached
        //  AND
        //  read count is less than burn limit, or no limit set
        //  AND
        //  has been read in the last N days where N is the arg --gc-days OR N is 0 (no GC)
        if (p.expiration == 0 || p.expiration > timenow)
            && (p.read_count < p.burn_after_reads || p.burn_after_reads == 0)
            && (p.last_read_days_ago() < ARGS.gc_days || ARGS.gc_days == 0)
        {
            // keep
            true
        } else {
            removed_ids.push(p.id);
            false
        }
    });

    for id in removed_ids {
        delete(Some(pastas), Some(id));
    }

    // Remove the attachment folders that no paste in the database points at:
    // those of removed pastes and of interrupted uploads. A burned paste's
    // files stay while the viewer who used it up can still fetch them.

    // Create a Set of valid IDs currently in the database
    let valid_ids: std::collections::HashSet<String> = pastas
        .iter()
        .map(|p| p.id_as_animals())
        .collect();

    let attachments_path = format!("{}/attachments", ARGS.data_dir);
    
    if let Ok(entries) = fs::read_dir(&attachments_path) {
        for entry in entries.flatten() {
            if let Ok(file_type) = entry.file_type() {
                if file_type.is_dir() {
                    if let Some(dir_name) = entry.file_name().to_str() {
                        if !valid_ids.contains(dir_name)
                            && !is_in_progress(dir_name)
                            && !is_being_viewed(dir_name)
                        {
                            log::info!("Removing attachment directory: {}", dir_name);
                            if let Err(e) = fs::remove_dir_all(entry.path()) {
                                log::error!("Failed to remove orphaned upload {}: {}", dir_name, e);
                            }
                        }
                    }
                }
            }
        }
    }
}

pub fn string_to_qr_svg(str: &str) -> String {
    qrcode_generator::to_svg_to_string(str, QrCodeEcc::Low, 256, None::<&str>).unwrap()
}

/// `pasta_type` of a paste whose text is `content`.
pub fn text_pasta_type(content: &str) -> &'static str {
    if !content.is_empty() && is_valid_url(content) {
        "url"
    } else {
        "text"
    }
}

/// Schemes the shortener redirects to. Others, such as `javascript:` or
/// `data:`, would act in the visitor's browser instead of opening a website.
const WEB_SCHEMES: [&str; 2] = ["http://", "https://"];

pub fn is_web_url(url: &str) -> bool {
    WEB_SCHEMES.iter().any(|scheme| {
        url.get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    })
}

fn is_valid_url(url: &str) -> bool {
    let finder = LinkFinder::new();
    let spans: Vec<_> = finder.spans(url).collect();
    spans[0].as_str() == url && Some(&LinkKind::Url) == spans[0].kind()
}
