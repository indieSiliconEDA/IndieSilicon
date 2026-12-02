//! HTTPS download with resume, and streaming SHA-256.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

use reqwest::StatusCode;
use reqwest::blocking::Client;
use reqwest::header::{CONTENT_RANGE, RANGE};
use sha2::{Digest, Sha256};

use crate::error::{IoContext, Result, SetupError};

#[derive(Debug, Clone)]
pub struct DownloadOptions {
    /// Allow plain `http://` to a loopback address. For tests only; off by default.
    pub allow_loopback_http: bool,
    /// How many times to reconnect and resume after a broken connection.
    pub max_retries: u32,
    pub connect_timeout: Duration,
    /// Bytes requested per range request.
    pub chunk_size: u64,
    /// Time allowed for one range request, body included. A stall longer than this fails
    /// the request, which is then retried and resumed.
    pub chunk_timeout: Duration,
}

impl Default for DownloadOptions {
    fn default() -> Self {
        Self {
            allow_loopback_http: false,
            max_retries: 5,
            connect_timeout: Duration::from_secs(30),
            chunk_size: 16 << 20,
            chunk_timeout: Duration::from_secs(120),
        }
    }
}

fn url_allowed(url: &reqwest::Url, allow_loopback_http: bool) -> bool {
    match url.scheme() {
        "https" => true,
        "http" if allow_loopback_http => matches!(
            url.host_str(),
            Some("127.0.0.1" | "localhost" | "[::1]" | "::1")
        ),
        _ => false,
    }
}

fn client(opts: &DownloadOptions) -> Result<Client> {
    let allow = opts.allow_loopback_http;
    Client::builder()
        .user_agent(concat!("indie-setup/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(opts.connect_timeout)
        // A redirect may only lead to another allowed URL (never https -> http).
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() >= 10 {
                attempt.error("too many redirects")
            } else if url_allowed(attempt.url(), allow) {
                attempt.follow()
            } else {
                attempt.error("redirect to a non-https URL")
            }
        }))
        .build()
        .map_err(|e| SetupError::Download(e.to_string()))
}

/// Downloads `url` into `part`, resuming from whatever is already there. `part` holds
/// the complete file on success. `progress(done, total)` is called as bytes arrive.
pub fn download(
    url: &str,
    part: &Path,
    expected_size: Option<u64>,
    opts: &DownloadOptions,
    progress: &mut dyn FnMut(u64, Option<u64>),
    cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    let parsed =
        reqwest::Url::parse(url).map_err(|e| SetupError::Download(format!("{url}: {e}")))?;
    if !url_allowed(&parsed, opts.allow_loopback_http) {
        return Err(SetupError::InsecureUrl(url.to_string()));
    }
    let client = client(opts)?;
    let mut failures = 0;
    loop {
        match attempt(
            &client,
            &parsed,
            part,
            expected_size,
            opts,
            progress,
            cancelled,
        ) {
            Ok(()) => return Ok(()),
            Err(Attempt::Fatal(e)) => return Err(e),
            Err(Attempt::Retry(why)) => {
                if cancelled() {
                    return Err(SetupError::Cancelled);
                }
                failures += 1;
                if failures > opts.max_retries {
                    return Err(SetupError::Download(format!(
                        "{why} (gave up after {} retries; run `indie setup` again to resume)",
                        opts.max_retries
                    )));
                }
                std::thread::sleep(Duration::from_millis(250 * u64::from(failures)));
            }
        }
    }
}

enum Attempt {
    /// Worth reconnecting (and resuming).
    Retry(String),
    Fatal(SetupError),
}

impl From<SetupError> for Attempt {
    fn from(e: SetupError) -> Self {
        Attempt::Fatal(e)
    }
}

fn attempt(
    client: &Client,
    url: &reqwest::Url,
    part: &Path,
    expected_size: Option<u64>,
    opts: &DownloadOptions,
    progress: &mut dyn FnMut(u64, Option<u64>),
    cancelled: &dyn Fn() -> bool,
) -> std::result::Result<(), Attempt> {
    let mut total = expected_size;
    // The download is a series of bounded range requests, each with its own total timeout.
    // That is how a stalled connection is detected (reqwest's blocking client has no
    // read timeout) and it makes every request resumable on its own.
    loop {
        let mut have = fs::metadata(part).map(|m| m.len()).unwrap_or(0);
        if let Some(t) = total {
            if have == t {
                progress(have, Some(t));
                return Ok(());
            }
            if have > t {
                fs::remove_file(part).ctx(|| format!("removing {}", part.display()))?;
                have = 0;
            }
        }
        let mut last = have + opts.chunk_size.max(1) - 1;
        if let Some(t) = total {
            last = last.min(t - 1);
        }
        let resp = client
            .get(url.clone())
            .header(RANGE, format!("bytes={have}-{last}"))
            .timeout(opts.chunk_timeout)
            .send()
            .map_err(|e| Attempt::Retry(format!("request failed: {e}")))?;
        let status = resp.status();
        let append;
        if status == StatusCode::PARTIAL_CONTENT {
            // "bytes <start>-<end>/<total>"
            let cr = resp
                .headers()
                .get(CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            if !cr.starts_with(&format!("bytes {have}-")) {
                return Err(SetupError::Download(format!(
                    "server sent Content-Range `{cr}` for a request starting at {have}"
                ))
                .into());
            }
            if let Some(t) = cr.rsplit('/').next().and_then(|t| t.parse::<u64>().ok()) {
                total = Some(t);
            }
            append = true;
        } else if status == StatusCode::OK {
            // The server ignored Range: it sends the whole file, so start over.
            total = total.or_else(|| resp.content_length());
            append = false;
        } else if status == StatusCode::RANGE_NOT_SATISFIABLE && have > 0 {
            fs::remove_file(part).ctx(|| format!("removing {}", part.display()))?;
            return Err(Attempt::Retry("stale partial file, restarting".into()));
        } else if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS {
            return Err(Attempt::Retry(format!("server answered {status}")));
        } else {
            return Err(SetupError::Download(format!("{url}: server answered {status}")).into());
        }
        let Some(total_known) = total else {
            return Err(
                SetupError::Download("server did not say how large the file is".into()).into(),
            );
        };

        let mut file = if append {
            OpenOptions::new().create(true).append(true).open(part)
        } else {
            File::create(part)
        }
        .ctx(|| format!("opening {}", part.display()))?;
        let mut done = if append { have } else { 0 };
        let expect_body = resp.content_length();
        let mut body = 0u64;
        progress(done, Some(total_known));

        let mut resp = resp;
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            if cancelled() {
                return Err(SetupError::Cancelled.into());
            }
            let n = match resp.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) => return Err(Attempt::Retry(format!("connection broke: {e}"))),
            };
            file.write_all(&buf[..n])
                .ctx(|| format!("writing {}", part.display()))?;
            done += n as u64;
            body += n as u64;
            progress(done, Some(total_known));
        }
        file.flush().ctx(|| format!("writing {}", part.display()))?;
        if expect_body.is_some_and(|e| body < e) {
            return Err(Attempt::Retry(format!(
                "connection closed after {done} of {total_known} bytes"
            )));
        }
        if done > total_known {
            let _ = fs::remove_file(part);
            return Err(SetupError::Download(format!(
                "received {done} bytes, expected {total_known}"
            ))
            .into());
        }
        if body == 0 {
            return Err(Attempt::Retry("server sent an empty body".into()));
        }
        // Loop: either finished (have == total) or fetch the next chunk.
    }
}

/// SHA-256 of a file as lowercase hex. `progress(bytes_done)` is called periodically.
pub fn sha256_file(
    path: &Path,
    progress: &mut dyn FnMut(u64),
    cancelled: &dyn Fn() -> bool,
) -> Result<String> {
    let mut f = File::open(path).ctx(|| format!("opening {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    let mut done = 0u64;
    loop {
        if cancelled() {
            return Err(SetupError::Cancelled);
        }
        let n = f
            .read(&mut buf)
            .ctx(|| format!("reading {}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        done += n as u64;
        progress(done);
    }
    Ok(hex(&hasher.finalize()))
}

pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}
