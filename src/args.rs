use clap::Parser;
use lazy_static::lazy_static;
use serde::Serialize;
use std::convert::Infallible;
use std::fmt;
use std::net::IpAddr;
use std::str::FromStr;
use crate::fs;

/// The admin password earlier versions came with. Everyone knows it, so it is
/// treated like no password at all.
const PUBLISHED_ADMIN_PASSWORD: &str = "m1cr0b1n";

lazy_static! {
    pub static ref ARGS: Args = Args::parse();
}

#[derive(Parser, Debug, Clone, Serialize)]
#[clap(author, version, about, long_about = None)]
pub struct Args {
    #[clap(long, env = "MICROBIN_BASIC_AUTH_USERNAME")]
    pub auth_basic_username: Option<SecretArg>,

    #[clap(long, env = "MICROBIN_BASIC_AUTH_PASSWORD")]
    pub auth_basic_password: Option<SecretArg>,

    #[clap(long, env = "MICROBIN_ADMIN_USERNAME", default_value = "admin")]
    pub auth_admin_username: SecretArg,

    /// Admin access stays off until this is set.
    #[clap(long, env = "MICROBIN_ADMIN_PASSWORD", default_value = "")]
    pub auth_admin_password: SecretArg,

    #[clap(long, env = "MICROBIN_EDITABLE", action = clap::ArgAction::Set, default_value_t = true)]
    pub editable: bool,

    #[clap(long, env = "MICROBIN_FOOTER_TEXT")]
    pub footer_text: Option<String>,

    #[clap(long, env = "MICROBIN_HIDE_FOOTER")]
    pub hide_footer: bool,

    #[clap(long, env = "MICROBIN_HIDE_HEADER")]
    pub hide_header: bool,

    #[clap(long, env = "MICROBIN_HIDE_LOGO")]
    pub hide_logo: bool,

    #[clap(long, env = "MICROBIN_NO_LISTING")]
    pub no_listing: bool,

    #[clap(long, env = "MICROBIN_HIGHLIGHTSYNTAX", action = clap::ArgAction::Set, default_value_t = true)]
    pub highlightsyntax: bool,

    #[clap(short, long, env = "MICROBIN_PORT", default_value_t = 8080)]
    pub port: u16,

    #[clap(short, long, env="MICROBIN_BIND", default_value_t = IpAddr::from([0, 0, 0, 0]))]
    pub bind: IpAddr,

    #[clap(long, env = "MICROBIN_PRIVATE", action = clap::ArgAction::Set, default_value_t = true)]
    pub private: bool,

    #[clap(long, env = "MICROBIN_PURE_HTML")]
    pub pure_html: bool,

    #[clap(long, env = "MICROBIN_JSON_DB")]
    pub json_db: bool,

    #[clap(long, env = "MICROBIN_PUBLIC_PATH")]
    pub public_path: Option<PublicUrl>,

    #[clap(long, env = "MICROBIN_SHORT_PATH")]
    pub short_path: Option<PublicUrl>,

    #[clap(long, env = "MICROBIN_UPLOADER_PASSWORD")]
    pub uploader_password: Option<SecretArg>,

    #[clap(long, env = "MICROBIN_READONLY")]
    pub readonly: bool,

    #[clap(long, env = "MICROBIN_SHOW_READ_STATS", action = clap::ArgAction::Set, default_value_t = true)]
    pub show_read_stats: bool,

    #[clap(long, env = "MICROBIN_TITLE")]
    pub title: Option<String>,

    #[clap(short, long, env = "MICROBIN_THREADS", default_value_t = 1)]
    pub threads: u8,

    #[clap(short, long, env = "MICROBIN_GC_DAYS", default_value_t = 90)]
    pub gc_days: u16,

    #[clap(long, env = "MICROBIN_ENABLE_BURN_AFTER", action = clap::ArgAction::Set, default_value_t = true)]
    pub enable_burn_after: bool,

    #[clap(short, long, env = "MICROBIN_DEFAULT_BURN_AFTER", default_value_t = 0)]
    pub default_burn_after: u16,

    /// Ask before showing a paste that this read will delete.
    #[clap(long, env = "MICROBIN_WARN_BEFORE_BURN", action = clap::ArgAction::Set, default_value_t = false)]
    pub warn_before_burn: bool,

    /// Length of new upload addresses, in animal names (hash ids grow alike).
    /// Longer addresses are harder to guess.
    #[clap(long, env = "MICROBIN_ID_LENGTH", default_value_t = 3,
        value_parser = clap::value_parser!(u32).range(1..=10))]
    pub id_length: u32,

    #[clap(long, env = "MICROBIN_WIDE")]
    pub wide: bool,

    #[clap(long, env = "MICROBIN_QR")]
    pub qr: bool,

    #[clap(long, env = "MICROBIN_ETERNAL_PASTA")]
    pub eternal_pasta: bool,

    #[clap(long, env = "MICROBIN_ENABLE_READONLY", action = clap::ArgAction::Set, default_value_t = true)]
    pub enable_readonly: bool,

    #[clap(long, env = "MICROBIN_DEFAULT_EXPIRY", default_value = "24hour")]
    pub default_expiry: String,

    #[clap(long, env = "MICROBIN_MAX_EXPIRY", default_value = "1week")]
    pub max_expiry: String,

    #[clap(long, env = "MICROBIN_DATA_DIR", default_value = "microbin_data")]
    pub data_dir: String,

    #[clap(short, long, env = "MICROBIN_NO_FILE_UPLOAD")]
    pub no_file_upload: bool,

    #[clap(long, env = "MICROBIN_CUSTOM_CSS")]
    pub custom_css: Option<String>,

    #[clap(long, env = "MICROBIN_HASH_IDS")]
    pub hash_ids: bool,

    #[clap(long, env = "MICROBIN_LIST_SERVER")]
    pub list_server: bool,

    #[clap(long, env = "MICROBIN_DISABLE_TELEMETRY")]
    pub disable_telemetry: bool,

    #[clap(long, env = "MICROBIN_DISABLE_UPDATE_CHECKING")]
    pub disable_update_checking: bool,

    #[clap(long, env = "MICROBIN_ENCRYPTION_CLIENT_SIDE", action = clap::ArgAction::Set, default_value_t = true)]
    pub encryption_client_side: bool,

    #[clap(long, env = "MICROBIN_ENCRYPTION_SERVER_SIDE", action = clap::ArgAction::Set, default_value_t = true)]
    pub encryption_server_side: bool,

    #[clap(long, env = "MICROBIN_DEFAULT_PRIVACY")]
    pub default_privacy: Option<String>,

    #[clap(
        long,
        env = "MICROBIN_MAX_FILE_SIZE_ENCRYPTED_MB",
        default_value_t = 256
    )]
    pub max_file_size_encrypted_mb: usize,

    #[clap(
        long,
        env = "MICROBIN_MAX_FILE_SIZE_UNENCRYPTED_MB",
        default_value_t = 2048
    )]
    pub max_file_size_unencrypted_mb: usize,



    #[clap(long, env = "MICROBIN_DEFAULT_VIEW", default_value = "gallery")]
    pub default_view: String,
}

impl Args {
    pub fn admin_enabled(&self) -> bool {
        !self.auth_admin_password.is_empty()
            && *self.auth_admin_password != PUBLISHED_ADMIN_PASSWORD
    }

    /// Whether `password` grants admin rights.
    pub fn is_admin_password(&self, password: &str) -> bool {
        self.admin_enabled() && *self.auth_admin_password == password
    }

    pub fn public_path_as_str(&self) -> String {
        if self.public_path.is_some() {
            self.public_path.as_ref().unwrap().to_string()
        } else {
            String::from("")
        }
    }

    pub fn short_path_as_str(&self) -> String {
        if self.short_path.is_some() {
            self.short_path.as_ref().unwrap().to_string()
        } else if self.public_path.is_some() {
            self.public_path.as_ref().unwrap().to_string()
        } else {
            String::from("")
        }
    }

    pub fn max_expiry_index(&self) -> usize {
        let options = &[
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
        options.iter().position(|&x| x == self.max_expiry).unwrap_or(5)
    }

    pub fn without_secrets(self) -> Args {
        Args {
            auth_basic_username: None,
            auth_basic_password: None,
            auth_admin_username: crate::args::SecretArg(String::from("")),
            auth_admin_password: crate::args::SecretArg(String::from("")),
            editable: self.editable,
            footer_text: self.footer_text,
            hide_footer: self.hide_footer,
            hide_header: self.hide_header,
            hide_logo: self.hide_logo,
            no_listing: self.no_listing,
            highlightsyntax: self.highlightsyntax,
            port: self.port,
            bind: self.bind,
            private: self.private,
            pure_html: self.pure_html,
            json_db: self.json_db,
            public_path: self.public_path,
            short_path: self.short_path,
            uploader_password: None,
            readonly: self.readonly,
            show_read_stats: self.show_read_stats,
            title: self.title,
            list_server: self.list_server,
            threads: self.threads,
            gc_days: self.gc_days,
            enable_burn_after: self.enable_burn_after,
            default_burn_after: self.default_burn_after,
            warn_before_burn: self.warn_before_burn,
            id_length: self.id_length,
            wide: self.wide,
            qr: self.qr,
            eternal_pasta: self.eternal_pasta,
            enable_readonly: self.enable_readonly,
            default_expiry: self.default_expiry,
            max_expiry: self.max_expiry,
            data_dir: String::from(""),
            no_file_upload: self.no_file_upload,
            custom_css: self.custom_css,
            hash_ids: self.hash_ids,
            disable_telemetry: self.disable_telemetry,
            encryption_client_side: self.encryption_client_side,
            encryption_server_side: self.encryption_server_side,
            default_privacy: None,
            max_file_size_encrypted_mb: self.max_file_size_encrypted_mb,
            max_file_size_unencrypted_mb: self.max_file_size_unencrypted_mb,
            disable_update_checking: self.disable_update_checking,

            default_view: self.default_view,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PublicUrl(pub String);

impl fmt::Display for PublicUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SecretArg(pub String);

impl FromStr for SecretArg {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if let Some(path) = s.strip_prefix("file://").or_else(|| s.strip_prefix("file:")) {
            // Read value from file
            fs::read_to_string(path)
                .map(|content| SecretArg(content.trim().to_string()))
                .map_err(|e| format!("Failed to read secret from {}: {}", path, e))
        } else {
            // Use the raw string provided
            Ok(SecretArg(s.to_string()))
        }
    }
}

// Allow it to be treated like a string automatically
impl std::ops::Deref for SecretArg {
    type Target = String;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl FromStr for PublicUrl {
    type Err = Infallible;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let uri = s.strip_suffix('/').unwrap_or(s).to_owned();
        Ok(PublicUrl(uri))
    }
}
