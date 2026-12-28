use bytesize::ByteSize;
use chrono::{Datelike, Local, TimeZone, Timelike};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::args::ARGS;
use crate::util::animalnumbers::{to_animal_names, to_u64 as animal_names_to_u64};
use crate::util::crypto::{decrypt_bytes, decrypt_text};
use crate::util::hashids::{to_hashids, to_u64 as hashid_to_u64};
use crate::util::syntaxhighlighter::html_highlight;

/// Replaced in uploaded file names: spaces, and characters that are markup or
/// that file systems and HTTP headers do not allow.
const UNSAFE_NAME_CHARS: &str = " <>:\"\\|?*";

/// Besides video and audio, the only types a browser may render from our origin.
/// Anything else, SVG and HTML above all, could run script there and is sent as
/// a download.
const INLINE_TYPES: [&str; 8] = [
    "application/pdf",
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
    "image/bmp",
    "image/avif",
    "image/x-icon",
];
const INLINE_MEDIA_PREFIXES: [&str; 2] = ["video/", "audio/"];

#[derive(Serialize, Deserialize, PartialEq, Debug, Eq, Clone)]
pub struct PastaFile {
    pub name: String,
    pub size: ByteSize,
}

impl PastaFile {
    pub fn from_unsanitized(path: &str) -> Result<Self, &'static str> {
        let path = Path::new(path);
        let name = path.file_name().ok_or("Path did not contain a file name")?;
        let name = name
            .to_string_lossy()
            .replace(|c: char| c.is_control() || UNSAFE_NAME_CHARS.contains(c), "_");
        Ok(Self {
            name,
            size: ByteSize::b(0),
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn url_encoded_name(&self) -> String {
        utf8_percent_encode(&self.name, NON_ALPHANUMERIC).to_string()
    }

    pub fn display_name(&self) -> &str {
        self.name.strip_suffix(".enc").unwrap_or(&self.name)
    }

    pub fn is_image(&self) -> bool {
        let lowercase_name = self.name.to_lowercase();
        let extensions = [
            ".jpg", ".jpeg", ".png", ".gif", ".bmp", ".webp", ".ico", ".svg", ".tiff", ".tif",
            ".jfif", ".pjpeg", ".pjp", ".avif", ".jxl", ".heif",
        ];
        extensions.iter().any(|&ext| lowercase_name.ends_with(ext))
    }

    pub fn safe_to_show_inline(&self) -> bool {
        mime_guess::from_path(&self.name)
            .first_raw()
            .is_some_and(|mime| {
                INLINE_TYPES.contains(&mime)
                    || INLINE_MEDIA_PREFIXES
                        .iter()
                        .any(|prefix| mime.starts_with(prefix))
            })
    }

    pub fn is_video(&self) -> bool {
        let lowercase_name = self.name.to_lowercase();
        let extensions = [
            ".mp4", ".mov", ".wmv", ".webm", ".avi", ".flv", ".mkv", ".mts",
        ];
        extensions.iter().any(|&ext| lowercase_name.ends_with(ext))
    }

    pub fn embeddable(&self) -> bool {
        self.is_image() || self.is_video()
    }

    pub fn extension(&self) -> String {
        std::path::Path::new(&self.name)
            .extension()
            .and_then(std::ffi::OsStr::to_str)
            .unwrap_or("FILE")
            .to_uppercase()
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Pasta {
    pub id: u64,
    pub content: String,
    pub file: Option<PastaFile>,
    #[serde(default)]
    pub attachments: Option<Vec<PastaFile>>,
    pub extension: String,
    pub private: bool,
    pub readonly: bool,
    pub editable: bool,
    pub encrypt_server: bool,
    pub encrypt_client: bool,
    pub encrypted_key: Option<String>,
    pub created: i64,
    pub expiration: i64,
    pub last_read: i64,
    pub read_count: u64,
    pub burn_after_reads: u64,
    pub pasta_type: String,
}

/// The slug that addresses the paste with this id in URLs and on disk.
pub fn id_to_slug(id: u64) -> String {
    if ARGS.hash_ids {
        to_hashids(id)
    } else {
        to_animal_names(id)
    }
}

/// The paste id a slug names. Only the exact slug the server hands out is
/// accepted: id 0 is a real paste, so bad input must not fall back to it.
pub fn slug_to_id(slug: &str) -> Option<u64> {
    let id = if ARGS.hash_ids {
        hashid_to_u64(slug).ok()?
    } else {
        animal_names_to_u64(slug).ok()?
    };
    (id_to_slug(id) == slug).then_some(id)
}

impl Pasta {
    pub fn id_as_animals(&self) -> String {
        id_to_slug(self.id)
    }

    /// Whether the next read uses up a burn-after paste.
    pub fn is_on_last_read(&self) -> bool {
        self.burn_after_reads > 0 && self.read_count + 1 >= self.burn_after_reads
    }

    pub fn has_file(&self) -> bool {
        self.file.is_some()
    }

    /// The primary file followed by the other attachments.
    pub fn files(&self) -> impl Iterator<Item = &PastaFile> {
        self.file.iter().chain(self.attachments.iter().flatten())
    }

    /// The attached file a download asks for: the named one, or the primary file.
    pub fn file_named(&self, name: Option<&str>) -> Option<&PastaFile> {
        match name {
            Some(name) => self.files().find(|file| file.name() == name),
            None => self.file.as_ref(),
        }
    }

    /// Where the server-encrypted copy of an attached file is stored. Old
    /// uploads kept their only file as `data.enc`.
    pub fn encrypted_file_path(&self, file_name: &str) -> String {
        let directory = format!("{}/attachments/{}", ARGS.data_dir, self.id_as_animals());
        let path = format!("{directory}/{file_name}.enc");
        if Path::new(&path).exists() {
            path
        } else {
            format!("{directory}/data.enc")
        }
    }

    /// A copy for one response, with server-encrypted text decrypted. Decrypted
    /// text must never reach the stored paste, which is written to disk.
    pub fn readable(&self, password: &str) -> Pasta {
        let mut readable = self.clone();
        if self.encrypt_server {
            if let Ok(content) = decrypt_text(&self.content, password) {
                readable.content = content;
            }
        }
        readable
    }

    /// Whether `password` may view or change this paste. An empty password never
    /// matches, and neither does a paste that was not protected with one.
    pub fn verify_password(&self, password: &str) -> bool {
        if password.is_empty() {
            return false;
        }
        // Read-only and private pastes keep their id, encrypted with the password.
        // For secret pastes this field holds the browser's encrypted key instead.
        let verifier = self.encrypted_key.as_deref().filter(|key| !key.is_empty());
        if let (false, Some(verifier)) = (self.encrypt_client, verifier) {
            return decrypt_text(verifier, password).is_ok_and(|id| id == self.id.to_string());
        }
        if self.readonly || !self.encrypt_server {
            return false;
        }
        // pastes without a verifier: the password must open what they hold
        if !self.content.is_empty() {
            return decrypt_text(&self.content, password).is_ok();
        }
        self.files().next().is_some_and(|file| {
            fs::read(self.encrypted_file_path(file.name()))
                .is_ok_and(|encrypted| decrypt_bytes(&encrypted, password).is_ok())
        })
    }

    pub fn total_size_as_string(&self) -> String {
        let mut total_size_bytes = self.content.as_bytes().len();
        if let Some(file) = &self.file {
            total_size_bytes += file.size.as_u64() as usize;
        }
        if let Some(attachments) = &self.attachments {
            for attachment in attachments {
                total_size_bytes += attachment.size.as_u64() as usize;
            }
        }

        if total_size_bytes < 1024 {
            format!("{} B", total_size_bytes)
        } else if total_size_bytes < 1024 * 1024 {
            format!("{} KB", total_size_bytes / 1024)
        } else if total_size_bytes < 1024 * 1024 * 1024 {
            format!("{} MB", total_size_bytes / (1024 * 1024))
        } else {
            format!("{} GB", total_size_bytes / (1024 * 1024 * 1024))
        }
    }

    pub fn file_embeddable(&self) -> bool {
        return self.has_file()
            && self.file.as_ref().unwrap().embeddable()
            && !(self.encrypt_server || self.encrypt_client);
    }

    pub fn created_as_string(&self) -> String {
        Local.timestamp_opt(self.created, 0).map(|date| {
            format!(
                "{:02}-{:02} {:02}:{:02}",
                date.month(),
                date.day(),
                date.hour(),
                date.minute(),
            )
        }).earliest().unwrap_or_else(|| {
            log::error!("Failed to process created date");
            String::from("Unknow")
        })
    }

    pub fn expiration_as_string(&self) -> String {
        if self.expiration == 0 {
            String::from("Never")
        } else {
            Local.timestamp_opt(self.expiration, 0).map(|date| {
                format!(
                    "{:02}-{:02} {:02}:{:02}",
                    date.month(),
                    date.day(),
                    date.hour(),
                    date.minute(),
                )
            }).earliest().unwrap_or_else(|| {
                log::error!("Failed to process expiration");
                String::from("Never")
            })
        }
    }

    pub fn last_read_time_ago_as_string(&self) -> String {
        // get current unix time in seconds
        let timenow: i64 = match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(n) => n.as_secs(),
            Err(_) => {
                log::error!("SystemTime before UNIX EPOCH!");
                0
            }
        } as i64;

        // get seconds since last read and convert it to days
        let days = ((timenow - self.last_read) / 86400) as u16;
        if days > 1 {
            return format!("{} days ago", days);
        };

        // it's less than 1 day, let's do hours then
        let hours = ((timenow - self.last_read) / 3600) as u16;
        if hours > 1 {
            return format!("{} hours ago", hours);
        };

        // it's less than 1 hour, let's do minutes then
        let minutes = ((timenow - self.last_read) / 60) as u16;
        if minutes > 1 {
            return format!("{} minutes ago", minutes);
        };

        // it's less than 1 minute, let's do seconds then
        let seconds = (timenow - self.last_read) as u16;
        if seconds > 1 {
            return format!("{} seconds ago", seconds);
        };

        // it's less than 1 second?????
        String::from("just now")
    }

    pub fn short_last_read_time_ago_as_string(&self) -> String {
        // get current unix time in seconds
        let timenow: i64 = match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(n) => n.as_secs(),
            Err(_) => {
                log::error!("SystemTime before UNIX EPOCH!");
                0
            }
        } as i64;

        // get seconds since last read and convert it to days
        let days = ((timenow - self.last_read) / 86400) as u16;
        if days > 1 {
            return format!("{} d ago", days);
        };

        // it's less than 1 day, let's do hours then
        let hours = ((timenow - self.last_read) / 3600) as u16;
        if hours > 1 {
            return format!("{} h ago", hours);
        };

        // it's less than 1 hour, let's do minutes then
        let minutes = ((timenow - self.last_read) / 60) as u16;
        if minutes > 1 {
            return format!("{} m ago", minutes);
        };

        // it's less than 1 minute, let's do seconds then
        let seconds = (timenow - self.last_read) as u16;
        if seconds > 1 {
            return format!("{} s ago", seconds);
        };

        // it's less than 1 second?????
        String::from("just now")
    }

    pub fn last_read_days_ago(&self) -> u16 {
        // get current unix time in seconds
        let timenow: i64 = match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(n) => n.as_secs(),
            Err(_) => {
                log::error!("SystemTime before UNIX EPOCH!");
                0
            }
        } as i64;

        // get seconds since last read and convert it to days
        ((timenow - self.last_read) / 86400) as u16
    }

    pub fn content_syntax_highlighted(&self) -> String {
        html_highlight(&self.content, &self.extension)
    }

    pub fn content_not_highlighted(&self) -> String {
        html_highlight(&self.content, "txt")
    }

    pub fn content_escaped(&self) -> String {
        html_escape::encode_text(
            &self
                .content
                .replace('\\', "\\\\")
                .replace('`', "\\`")
                .replace('$', "\\$"),
        )
        .to_string()
    }

    pub fn content_textarea_safe(&self) -> String {
        html_escape::encode_text(&self.content).to_string()
    }
}

impl fmt::Display for Pasta {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_files_that_cannot_run_script_may_be_shown_inline() {
        let shown = |name: &str| PastaFile::from_unsanitized(name).unwrap().safe_to_show_inline();
        for name in [
            "a.png", "a.JPG", "a.jpeg", "a.gif", "a.webp", "a.bmp", "a.ico", "a.pdf", "a.mp4",
            "a.webm", "a.mov", "a.mp3", "a.ogg", "a.wav",
        ] {
            assert!(shown(name), "{name} should preview inline");
        }
        for name in ["a.svg", "a.SVG", "a.html", "a.xml", "a.js", "png", "a.png.svg"] {
            assert!(!shown(name), "{name} must be a download");
        }
    }

    #[test]
    fn uploaded_names_lose_paths_and_markup_but_keep_ordinary_characters() {
        let cases = [
            ("../../etc/passwd", "passwd"),
            ("a<svg\tonload=x>.txt", "a_svg_onload=x_.txt"),
            ("x\"onfocus=\r\n.png", "x_onfocus=__.png"),
            ("Q&A (final) résumé's-v2.pdf", "Q&A_(final)_résumé's-v2.pdf"),
        ];
        for (uploaded, stored) in cases {
            let file = PastaFile::from_unsanitized(uploaded).expect(uploaded);
            assert_eq!(file.name(), stored, "for upload name {uploaded:?}");
        }
    }
}
