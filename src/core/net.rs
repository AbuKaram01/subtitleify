// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! HTTPS access for the tool installer: the [`Fetch`] implementation
//! `subtitleify setup` / `update` use.
//!
//! - Certificates are always verified, against the operating system's trust
//!   store (so company or proxy CAs that the system trusts keep working), and
//!   only `https://` URLs are accepted. `HTTPS_PROXY` / `ALL_PROXY` are
//!   honoured (ureq reads them from the environment by default).
//! - **Flaky connections are retried.** A connect timeout, a dropped
//!   connection or a 5xx answer is tried again (3 attempts, pausing 2 s then
//!   4 s). Answers like 404 or 403 are final and are not retried.
//! - Small answers are remembered for the rest of the run, so two tools that
//!   come from the same release (the PO Token provider and its plugin) read
//!   its page once.
//! - Whatever is downloaded is additionally checked against the release's
//!   published SHA-256 by `core::tools` before it is used.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

use super::tools::{Fetch, MAX_BYTES};
use crate::error::{Error, Result};

/// Largest text file (checksum list) that will be read.
const MAX_TEXT_BYTES: u64 = 1024 * 1024;

/// How many times a request that failed for a temporary reason is tried.
const ATTEMPTS: u32 = 3;

/// How long to wait for a connection to open.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

/// How long a single read from the connection may stall. This is deliberately
/// a per-read limit and not a deadline for the whole body: the downloads are
/// hundreds of megabytes and a slow line is not an error.
const READ_TIMEOUT: Duration = Duration::from_secs(60);

/// A failed request, and whether trying again could help.
#[derive(Debug, PartialEq, Eq)]
struct Failure {
    message: String,
    retry: bool,
}

impl Failure {
    fn retryable(message: impl Into<String>) -> Failure {
        Failure {
            message: message.into(),
            retry: true,
        }
    }

    fn fatal(message: impl Into<String>) -> Failure {
        Failure {
            message: message.into(),
            retry: false,
        }
    }
}

/// Runs `attempt` until it succeeds, fails for a reason that retrying can't
/// fix, or has been tried `attempts` times. Between tries it calls
/// `pause` with 2 s, then 4 s, … (a parameter so tests need not wait).
fn retry<T>(
    attempts: u32,
    pause: &dyn Fn(Duration),
    mut attempt: impl FnMut() -> Result<T, Failure>,
) -> Result<T> {
    let mut tried = 1;
    loop {
        match attempt() {
            Ok(value) => return Ok(value),
            Err(failure) if failure.retry && tried < attempts => {
                pause(Duration::from_secs(2 * 2u64.pow(tried - 1)));
                tried += 1;
            }
            Err(failure) => return Err(Error::new(failure.message)),
        }
    }
}

/// Whether an HTTP status is worth trying again (the server had a problem,
/// as opposed to "not found" or "forbidden", which a retry won't change).
fn status_is_temporary(code: u16) -> bool {
    (500..=599).contains(&code)
}

/// Whether a failed request is worth repeating. Errors that point at the
/// request itself (a bad address, a redirect loop, …) fail the same way every
/// time; everything else (timeouts, dropped connections, TLS hiccups) may not.
fn error_is_temporary(err: &ureq::Error) -> bool {
    use ureq::Error::*;
    match err {
        StatusCode(code) => status_is_temporary(*code),
        BadUri(_) | Http(_) | InvalidProxyUrl | RedirectFailed | TooManyRedirects
        | RequireHttpsOnly(_) => false,
        _ => true,
    }
}

/// Whether the problem is the network itself (as opposed to the server).
fn is_network_problem(err: &ureq::Error) -> bool {
    use ureq::Error::*;
    matches!(err, HostNotFound | ConnectionFailed | Io(_) | Timeout(_))
}

fn describe(url: &str, err: &ureq::Error) -> Failure {
    if let ureq::Error::StatusCode(code) = err {
        return Failure {
            message: format!("HTTP {code} for {url}"),
            retry: status_is_temporary(*code),
        };
    }

    // ureq's own text already names the address.
    let mut message = format!("Network error: {err}");
    if is_network_problem(err) {
        message.push_str(
            " — check your internet connection, VPN or HTTPS_PROXY, then run the command again",
        );
    }
    Failure {
        message,
        retry: error_is_temporary(err),
    }
}

fn require_https(url: &str) -> Result<()> {
    if url.starts_with("https://") {
        Ok(())
    } else {
        Err(Error::new(format!(
            "Refusing to use a non-HTTPS URL: {url}"
        )))
    }
}

/// Builds an HTTPS-only agent that trusts the operating system's
/// certificate store and follows at most `max_redirects` redirects (`0`
/// returns the redirect response itself instead of following it).
fn build_agent(user_agent: &str, max_redirects: u32) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let config = ureq::Agent::config_builder()
        .user_agent(user_agent)
        .https_only(true)
        .max_redirects(max_redirects)
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_per_read(Some(READ_TIMEOUT))
        .tls_config(tls)
        .build();
    ureq::Agent::new_with_config(config)
}

/// A pair of HTTP agents: one that follows redirects, and one that doesn't
/// (used to read where `…/releases/latest` points).
pub struct HttpFetch {
    follow: ureq::Agent,
    no_follow: ureq::Agent,
    /// Text answers already fetched this run, by URL.
    texts: RefCell<HashMap<String, String>>,
    /// Redirect targets already looked up this run, by URL.
    redirects: RefCell<HashMap<String, String>>,
}

impl HttpFetch {
    pub fn new() -> HttpFetch {
        let user_agent = format!("subtitleify/{}", env!("CARGO_PKG_VERSION"));
        HttpFetch {
            follow: build_agent(&user_agent, 5),
            no_follow: build_agent(&user_agent, 0),
            texts: RefCell::new(HashMap::new()),
            redirects: RefCell::new(HashMap::new()),
        }
    }

    /// One try at downloading `url` into `dest`.
    fn download_once(
        &self,
        url: &str,
        dest: &Path,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<(), Failure> {
        let resp = self.follow.get(url).call().map_err(|e| describe(url, &e))?;
        let total = resp.body().content_length();
        if total.is_some_and(|t| t > MAX_BYTES) {
            return Err(Failure::fatal(format!(
                "{url} is larger than the allowed download size"
            )));
        }

        let mut reader = resp.into_body().into_reader();
        let mut out = File::create(dest)
            .map_err(|e| Failure::fatal(format!("Could not create {}: {e}", dest.display())))?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut done: u64 = 0;
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|e| Failure::retryable(format!("Download interrupted: {e}")))?;
            if n == 0 {
                break;
            }
            done += n as u64;
            if done > MAX_BYTES {
                return Err(Failure::fatal(format!(
                    "{url} is larger than the allowed download size"
                )));
            }
            out.write_all(&buf[..n])
                .map_err(|e| Failure::fatal(format!("Could not write {}: {e}", dest.display())))?;
            progress(done, total);
        }
        out.flush().map_err(|e| Failure::fatal(e.to_string()))?;
        if let Some(t) = total {
            if done != t {
                return Err(Failure::retryable(format!(
                    "Download incomplete ({done} of {t} bytes)"
                )));
            }
        }
        Ok(())
    }
}

impl Default for HttpFetch {
    fn default() -> Self {
        HttpFetch::new()
    }
}

fn wait(d: Duration) {
    std::thread::sleep(d);
}

impl Fetch for HttpFetch {
    fn get_text(&self, url: &str) -> Result<String> {
        require_https(url)?;
        if let Some(text) = self.texts.borrow().get(url) {
            return Ok(text.clone());
        }
        let text = retry(ATTEMPTS, &wait, || {
            let resp = self.follow.get(url).call().map_err(|e| describe(url, &e))?;
            let mut text = String::new();
            resp.into_body()
                .into_reader()
                .take(MAX_TEXT_BYTES)
                .read_to_string(&mut text)
                .map_err(|e| Failure::retryable(format!("Could not read {url}: {e}")))?;
            Ok(text)
        })?;
        self.texts
            .borrow_mut()
            .insert(url.to_string(), text.clone());
        Ok(text)
    }

    fn redirect_location(&self, url: &str) -> Result<String> {
        require_https(url)?;
        if let Some(location) = self.redirects.borrow().get(url) {
            return Ok(location.clone());
        }
        let location = retry(ATTEMPTS, &wait, || {
            let resp = self
                .no_follow
                .get(url)
                .call()
                .map_err(|e| describe(url, &e))?;
            resp.headers()
                .get("location")
                .and_then(|value| value.to_str().ok())
                .map(str::to_string)
                .ok_or_else(|| {
                    Failure::fatal(format!(
                        "{url} did not redirect (HTTP {})",
                        resp.status().as_u16()
                    ))
                })
        })?;
        self.redirects
            .borrow_mut()
            .insert(url.to_string(), location.clone());
        Ok(location)
    }

    fn download(
        &self,
        url: &str,
        dest: &Path,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<()> {
        require_https(url)?;
        retry(ATTEMPTS, &wait, || {
            self.download_once(url, dest, &mut *progress)
        })
    }
}

// ── tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// Runs `retry` with a scripted list of results, recording the pauses.
    fn run_script(
        attempts: u32,
        script: Vec<Result<&'static str, Failure>>,
    ) -> (Result<&'static str, String>, usize, Vec<u64>) {
        let pauses = RefCell::new(Vec::new());
        let calls = Cell::new(0usize);
        let mut script = script.into_iter();
        let result = retry(attempts, &|d| pauses.borrow_mut().push(d.as_secs()), || {
            calls.set(calls.get() + 1);
            script.next().expect("more attempts than the script has")
        });
        let result = result.map_err(|error| error.to_string());
        (result, calls.get(), pauses.into_inner())
    }

    #[test]
    fn temporary_failures_are_retried_with_growing_pauses() {
        let (result, calls, pauses) = run_script(
            3,
            vec![
                Err(Failure::retryable("timed out")),
                Err(Failure::retryable("timed out")),
                Ok("done"),
            ],
        );
        assert_eq!(result, Ok("done"));
        assert_eq!(calls, 3);
        assert_eq!(pauses, vec![2, 4]);
    }

    #[test]
    fn a_failure_that_retrying_cannot_fix_stops_at_once() {
        let (result, calls, pauses) = run_script(3, vec![Err(Failure::fatal("HTTP 404"))]);
        assert_eq!(result, Err("HTTP 404".to_string()));
        assert_eq!(calls, 1);
        assert!(pauses.is_empty());
    }

    #[test]
    fn it_gives_up_after_the_last_attempt_with_the_last_message() {
        let (result, calls, pauses) = run_script(
            3,
            vec![
                Err(Failure::retryable("first")),
                Err(Failure::retryable("second")),
                Err(Failure::retryable("third")),
            ],
        );
        assert_eq!(result, Err("third".to_string()));
        assert_eq!(calls, 3);
        assert_eq!(pauses, vec![2, 4], "no pause after the final failure");
    }

    #[test]
    fn only_server_side_statuses_are_worth_retrying() {
        for code in [500, 502, 503, 504, 599] {
            assert!(status_is_temporary(code), "{code}");
        }
        for code in [200, 301, 403, 404, 429] {
            assert!(!status_is_temporary(code), "{code}");
        }
    }

    #[test]
    fn network_problems_are_retried_but_bad_requests_are_not() {
        use ureq::Error::*;
        let temporary = [
            ConnectionFailed,
            HostNotFound,
            Io(std::io::Error::other("reset by peer")),
            Timeout(ureq::Timeout::Connect),
        ];
        for err in &temporary {
            assert!(error_is_temporary(err), "{err:?}");
        }

        let permanent = [
            BadUri("not a uri".to_string()),
            InvalidProxyUrl,
            RedirectFailed,
            TooManyRedirects,
            RequireHttpsOnly("http://example.test".to_string()),
        ];
        for err in &permanent {
            assert!(!error_is_temporary(err), "{err:?}");
        }

        assert!(is_network_problem(&ConnectionFailed));
        assert!(is_network_problem(&HostNotFound));
        assert!(!is_network_problem(&TooManyRedirects));
    }

    #[test]
    fn plain_http_is_refused() {
        assert!(require_https("https://github.com/x").is_ok());
        let err = require_https("http://github.com/x")
            .unwrap_err()
            .to_string();
        assert!(err.contains("non-HTTPS"), "{err}");
        let fetch = HttpFetch::new();
        assert!(fetch.get_text("http://example.com").is_err());
        assert!(fetch.redirect_location("ftp://example.com").is_err());
    }
}
