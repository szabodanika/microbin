//! Black-box harness for the security tests: runs a real MicroBin binary with a
//! throwaway data directory and talks to it over HTTP.
//!
//! Set `MICROBIN_TEST_BIN` to another build (for example the unfixed one) to run
//! the same attacks against it.

#![allow(dead_code)]

use std::fs::File;
use std::io::Read;
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use reqwest::blocking::{Client, RequestBuilder};
use reqwest::redirect::Policy;

const BINARY_OVERRIDE_ENV: &str = "MICROBIN_TEST_BIN";
const HOST: &str = "127.0.0.1";
const BOUNDARY: &str = "microbin-test-boundary";
const START_TIMEOUT: Duration = Duration::from_secs(20);
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

const DATABASE_FILE: &str = "database.sqlite";
const ATTACHMENTS_DIR: &str = "attachments";
pub const STATUS_OK: u16 = 200;
pub const STATUS_FOUND: u16 = 302;

/// A persisted database row, reduced to what the security tests inspect.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredPasta {
    pub id: u64,
    pub content: String,
    pub read_count: u64,
}

pub struct Server {
    child: Child,
    dir: tempfile::TempDir,
    env: Vec<(String, String)>,
    pub url: String,
    port: u16,
    client: Client,
}

impl Server {
    pub fn start() -> Server {
        Server::start_with(&[])
    }

    pub fn start_with(env: &[(&str, &str)]) -> Server {
        let dir = tempfile::tempdir().expect("temp dir");
        // the JSON database path is relative to the working directory
        std::fs::create_dir_all(dir.path().join("pasta_data")).expect("json dir");
        let port = free_port();
        let env: Vec<(String, String)> = env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let child = spawn(&dir, port, &env);
        let client = Client::builder()
            .redirect(Policy::none())
            .timeout(REQUEST_TIMEOUT)
            .build()
            .expect("http client");
        let server = Server {
            child,
            dir,
            env,
            url: format!("http://{HOST}:{port}"),
            port,
            client,
        };
        server.wait_until_ready();
        server
    }

    /// Stops the process and starts it again on the same data directory.
    pub fn restart(&mut self) {
        self.stop();
        self.child = spawn(&self.dir, self.port, &self.env);
        self.wait_until_ready();
    }

    fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    fn wait_until_ready(&self) {
        let start = Instant::now();
        while TcpStream::connect((HOST, self.port)).is_err() {
            assert!(
                start.elapsed() < START_TIMEOUT,
                "server did not start:\n{}",
                self.log()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    pub fn address(&self) -> (&'static str, u16) {
        (HOST, self.port)
    }

    pub fn data_dir(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    pub fn work_dir(&self) -> PathBuf {
        self.dir.path().to_path_buf()
    }

    pub fn log(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("server.log")).unwrap_or_default()
    }

    pub fn get(&self, path: &str) -> Reply {
        self.send(self.client.get(format!("{}{path}", self.url)))
    }

    pub fn get_with(&self, path: &str, headers: &[(&str, &str)]) -> Reply {
        let mut request = self.client.get(format!("{}{path}", self.url));
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        self.send(request)
    }

    pub fn post(&self, path: &str, form: &Form) -> Reply {
        self.post_with(path, form, &[])
    }

    pub fn post_with(&self, path: &str, form: &Form, headers: &[(&str, &str)]) -> Reply {
        let mut request = self
            .client
            .post(format!("{}{path}", self.url))
            .header("Content-Type", multipart_content_type())
            .body(form.body());
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        self.send(request)
    }

    /// Like `get`, but a dropped connection is returned instead of panicking.
    pub fn try_get(&self, path: &str) -> Result<Reply, String> {
        self.try_send(self.client.get(format!("{}{path}", self.url)))
    }

    /// Like `post`, but a dropped connection is returned instead of panicking.
    pub fn try_post(&self, path: &str, form: &Form) -> Result<Reply, String> {
        self.try_send(
            self.client
                .post(format!("{}{path}", self.url))
                .header("Content-Type", multipart_content_type())
                .body(form.body()),
        )
    }

    /// A plain TCP connection for requests that must be sent byte by byte.
    pub fn connect(&self) -> TcpStream {
        let stream = TcpStream::connect((HOST, self.port)).expect("connect");
        stream
            .set_read_timeout(Some(REQUEST_TIMEOUT))
            .expect("read timeout");
        stream
            .set_write_timeout(Some(REQUEST_TIMEOUT))
            .expect("write timeout");
        stream
    }

    fn send(&self, request: RequestBuilder) -> Reply {
        match self.try_send(request) {
            Ok(reply) => reply,
            Err(error) => panic!("request failed: {error}\nserver log:\n{}", self.log()),
        }
    }

    fn try_send(&self, request: RequestBuilder) -> Result<Reply, String> {
        let response = request.send().map_err(|error| format!("{error:?}"))?;
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .map(|(k, v)| {
                (
                    k.as_str().to_string(),
                    String::from_utf8_lossy(v.as_bytes()).into_owned(),
                )
            })
            .collect();
        let body = response
            .bytes()
            .map_err(|error| format!("{error:?}"))?
            .to_vec();
        Ok(Reply {
            status,
            headers,
            body,
        })
    }

    /// True if the server still answers a normal request.
    pub fn is_alive(&self) -> bool {
        self.client
            .get(format!("{}/list", self.url))
            .send()
            .is_ok_and(|r| r.status().is_success())
    }

    /// The rows as persisted in the SQLite database, oldest first.
    pub fn stored_pastas(&self) -> Vec<StoredPasta> {
        let db =
            rusqlite::Connection::open(self.data_dir().join(DATABASE_FILE)).expect("open database");
        let mut query = db
            .prepare("SELECT id, content, read_count FROM pasta ORDER BY id")
            .expect("prepare select");
        let rows = query
            .query_map([], |row| {
                Ok(StoredPasta {
                    id: row.get(0)?,
                    content: row.get(1)?,
                    read_count: row.get(2)?,
                })
            })
            .expect("select pastas");
        rows.map(|row| row.expect("pasta row")).collect()
    }

    /// Path of an attachment on disk, as the server stores it.
    pub fn attachment_path(&self, slug: &str, filename: &str) -> PathBuf {
        self.data_dir()
            .join(ATTACHMENTS_DIR)
            .join(slug)
            .join(filename)
    }

    /// Every stored attachment with its bytes, to detect removal or replacement.
    pub fn attachments(&self) -> Vec<(PathBuf, Vec<u8>)> {
        let mut files = Vec::new();
        let root = self.data_dir().join(ATTACHMENTS_DIR);
        for dir in std::fs::read_dir(root).into_iter().flatten().flatten() {
            for file in std::fs::read_dir(dir.path())
                .into_iter()
                .flatten()
                .flatten()
            {
                let bytes = std::fs::read(file.path()).expect("read attachment");
                files.push((file.path(), bytes));
            }
        }
        files.sort();
        files
    }

    /// Uploads a paste and returns its slug.
    pub fn create(&self, form: &Form) -> String {
        let reply = self.post("/upload", form);
        let location = reply.location();
        let slug = location
            .trim_end_matches("/success")
            .rsplit('/')
            .next()
            .unwrap_or_default();
        assert!(
            reply.status == 302 && !slug.is_empty(),
            "upload failed: {} {}\n{}",
            reply.status,
            reply.text(),
            self.log()
        );
        slug.to_string()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Held while probing for a port and while starting a server: macOS cannot create
/// sockets close-on-exec atomically, so a server started at that moment would
/// inherit the probe and keep the port from the test that asked for it.
static PORT_PROBE: Mutex<()> = Mutex::new(());

fn free_port() -> u16 {
    let _no_spawn = PORT_PROBE.lock().unwrap_or_else(PoisonError::into_inner);
    TcpListener::bind((HOST, 0))
        .and_then(|l| l.local_addr())
        .expect("free port")
        .port()
}

fn spawn(dir: &tempfile::TempDir, port: u16, env: &[(String, String)]) -> Child {
    let binary = std::env::var(BINARY_OVERRIDE_ENV)
        .unwrap_or_else(|_| env!("CARGO_BIN_EXE_microbin").to_string());
    let log = File::options()
        .create(true)
        .append(true)
        .open(dir.path().join("server.log"))
        .expect("log file");
    let _no_probe = PORT_PROBE.lock().unwrap_or_else(PoisonError::into_inner);
    Command::new(binary)
        .current_dir(dir.path())
        .env_clear()
        .env("MICROBIN_BIND", HOST)
        .env("MICROBIN_PORT", port.to_string())
        .env("MICROBIN_DATA_DIR", "data")
        .env("MICROBIN_DISABLE_TELEMETRY", "true")
        .env("MICROBIN_DISABLE_UPDATE_CHECKING", "true")
        .envs(env.iter().cloned())
        .stdout(Stdio::from(log.try_clone().expect("log handle")))
        .stderr(Stdio::from(log))
        .spawn()
        .expect("start microbin")
}

/// The upload form of a server-encrypted paste.
pub fn private_paste(content: &str, password: &str) -> Form {
    Form::new()
        .text("content", content)
        .text("privacy", "private")
        .text("plain_key", password)
}

fn multipart_content_type() -> String {
    format!("multipart/form-data; boundary={BOUNDARY}")
}

/// Request line and headers of a multipart POST, for use with `Server::connect`.
pub fn multipart_head(path: &str, content_length: usize) -> String {
    format!(
        "POST {path} HTTP/1.1\r\nHost: {HOST}\r\nContent-Type: {}\r\nContent-Length: {content_length}\r\n\r\n",
        multipart_content_type()
    )
}

/// Reads exactly one response (head plus `Content-Length` bytes) off a connection,
/// leaving the connection usable for the next request.
pub fn read_response(stream: &mut TcpStream) -> Result<Reply, String> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match stream.read(&mut byte) {
            Ok(0) => return Err(format!("connection closed after {} bytes", head.len())),
            Ok(_) => head.push(byte[0]),
            Err(error) => return Err(format!("no response: {error}")),
        }
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let mut lines = head.lines();
    let status = lines
        .next()
        .and_then(|line| line.split(' ').nth(1))
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| format!("bad status line in {head:?}"))?;
    let headers = lines
        .filter_map(|line| line.split_once(": "))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let mut reply = Reply {
        status,
        headers,
        body: Vec::new(),
    };
    let length = reply.header("content-length").parse().unwrap_or(0);
    reply.body = vec![0; length];
    stream
        .read_exact(&mut reply.body)
        .map_err(|error| format!("truncated body: {error}"))?;
    Ok(reply)
}

pub struct Reply {
    pub status: u16,
    headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn header(&self, name: &str) -> &str {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map_or("", |(_, v)| v.as_str())
    }

    pub fn location(&self) -> &str {
        self.header("location")
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn contains(&self, needle: &str) -> bool {
        self.text().contains(needle)
    }

    /// The `Cookie` request header a browser would send back after this response.
    pub fn cookies(&self) -> String {
        self.headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie"))
            .filter_map(|(_, v)| v.split(';').next())
            .filter(|pair| !pair.ends_with('='))
            .collect::<Vec<_>>()
            .join("; ")
    }
}

/// The words MicroBin builds its default slugs from, in digit order.
const ANIMAL_NAMES: [&str; 64] = [
    "ant", "eel", "mole", "sloth", "ape", "emu", "monkey", "snail", "bat", "falcon", "mouse",
    "snake", "bear", "fish", "otter", "spider", "bee", "fly", "parrot", "squid", "bird", "fox",
    "panda", "swan", "bison", "frog", "pig", "tiger", "camel", "gecko", "pigeon", "toad", "cat",
    "goat", "pony", "turkey", "cobra", "goose", "pug", "turtle", "crow", "hawk", "rabbit", "viper",
    "deer", "horse", "rat", "wasp", "dog", "jaguar", "raven", "whale", "dove", "koala", "seal",
    "wolf", "duck", "lion", "shark", "worm", "eagle", "lizard", "sheep", "zebra",
];

/// Decodes an animal-name slug into the numeric paste id.
pub fn slug_to_id(slug: &str) -> u64 {
    slug.split('-').fold(0u64, |id, word| {
        let digit = ANIMAL_NAMES
            .iter()
            .position(|&name| name == word)
            .unwrap_or_else(|| panic!("slug {slug:?} has a non-animal word {word:?}"));
        id.checked_mul(ANIMAL_NAMES.len() as u64)
            .and_then(|id| id.checked_add(digit as u64))
            .unwrap_or_else(|| panic!("slug {slug:?} does not fit in 64 bits"))
    })
}

/// A multipart body written by hand so attacks control every byte of names and values.
#[derive(Default, Clone)]
pub struct Form {
    parts: Vec<u8>,
}

impl Form {
    pub fn new() -> Form {
        Form::default()
    }

    /// A "private" (server-side encrypted) upload, as the web form sends it.
    pub fn private(password: &str) -> Form {
        Form::new()
            .text("privacy", "private")
            .text("plain_key", password)
    }

    /// A "secret" upload: the browser encrypts with `random_key`, which is also
    /// what it later sends as the password.
    pub fn secret(random_key: &str) -> Form {
        Form::new()
            .text("privacy", "secret")
            .text("random_key", random_key)
            .text("encrypted_random_key", "00112233445566778899aabbccddeeff")
    }

    /// The form of every password prompt.
    pub fn password(password: &str) -> Form {
        Form::new().text("password", password)
    }

    pub fn text(self, name: &str, value: &str) -> Form {
        self.part(&format!("name=\"{name}\""), value.as_bytes())
    }

    pub fn bytes(self, name: &str, value: &[u8]) -> Form {
        self.part(&format!("name=\"{name}\""), value)
    }

    /// Attaches a file. Quotes and backslashes in the name are escaped as in a
    /// quoted header string, so the server receives them unchanged.
    pub fn file(self, filename: &str, content: &[u8]) -> Form {
        let escaped = filename.replace('\\', "\\\\").replace('"', "\\\"");
        self.part(&format!("name=\"file\"; filename=\"{escaped}\""), content)
    }

    fn part(mut self, disposition: &str, content: &[u8]) -> Form {
        self.parts.extend_from_slice(
            format!("--{BOUNDARY}\r\nContent-Disposition: form-data; {disposition}\r\n\r\n")
                .as_bytes(),
        );
        self.parts.extend_from_slice(content);
        self.parts.extend_from_slice(b"\r\n");
        self
    }

    pub fn body(&self) -> Vec<u8> {
        let mut body = self.parts.clone();
        body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
        body
    }
}
