// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! HTTPS access for the tool installer: the [`Fetch`] implementation
//! `subtitleify setup` / `update` use.
//!
//! - Certificates are always verified, against the operating system's trust
//!   store (so company or proxy CAs that the system trusts keep working), and
//!   only `https://` URLs are accepted. `HTTPS_PROXY` / `ALL_PROXY` are
//!   honoured.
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

/// Largest text file (checksum list) that will be read.
const MAX_TEXT_BYTES: u64 = 1024 * 1024;

/// How many times a request that failed for a temporary reason is tried.
const ATTEMPTS: u32 = 3;

/// How long to wait for a connection to open.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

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
) -> Result<T, String> {
    let mut tried = 1;
    loop {
        match attempt() {
            Ok(value) => return Ok(value),
            Err(failure) if failure.retry && tried < attempts => {
                pause(Duration::from_secs(2 * 2u64.pow(tried - 1)));
                tried += 1;
            }
            Err(failure) => return Err(failure.message),
        }
    }
}

/// Whether an HTTP status is worth trying again (the server had a problem,
/// as opposed to "not found" or "forbidden", which a retry won't change).
fn status_is_temporary(code: u16) -> bool {
    (500..=599).contains(&code)
}

/// Whether a connection-level problem is worth trying again.
fn transport_is_temporary(kind: ureq::ErrorKind) -> bool {
    use ureq::ErrorKind::*;
    !matches!(
        kind,
        InvalidUrl
            | UnknownScheme
            | InsecureRequestHttpsOnly
            | TooManyRedirects
            | InvalidProxyUrl
            | ProxyUnauthorized
    )
}

/// Whether the problem is the network itself (as opposed to the server).
fn is_network_problem(kind: ureq::ErrorKind) -> bool {
    use ureq::ErrorKind::*;
    matches!(kind, Dns | ConnectionFailed | Io | ProxyConnect)
}

fn describe(url: &str, err: ureq::Error) -> Failure {
    match err {
        ureq::Error::Status(code, _) => Failure {
            message: format!("HTTP {code} for {url}"),
            retry: status_is_temporary(code),
        },
        ureq::Error::Transport(t) => {
            // ureq's own text already names the address.
            let mut message = format!("Network error: {t}");
            if is_network_problem(t.kind()) {
                message.push_str(
                    " — check your internet connection, VPN or HTTPS_PROXY, then run the command again",
                );
            }
            Failure {
                message,
                retry: transport_is_temporary(t.kind()),
            }
        }
    }
}

fn require_https(url: &str) -> Result<(), String> {
    if url.starts_with("https://") {
        Ok(())
    } else {
        Err(format!("Refusing to use a non-HTTPS URL: {url}"))
    }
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
        let agent = |redirects: u32| {
            ureq::AgentBuilder::new()
                .user_agent(&user_agent)
                .try_proxy_from_env(true)
                .redirects(redirects)
                .timeout_connect(CONNECT_TIMEOUT)
                .timeout_read(Duration::from_secs(60))
                .build()
        };
        HttpFetch {
            follow: agent(5),
            no_follow: agent(0),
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
        let resp = self.follow.get(url).call().map_err(|e| describe(url, e))?;
        let total: Option<u64> = resp.header("content-length").and_then(|v| v.parse().ok());
        if total.is_some_and(|t| t > MAX_BYTES) {
            return Err(Failure::fatal(format!(
                "{url} is larger than the allowed download size"
            )));
        }

        let mut reader = resp.into_reader();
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
    fn get_text(&self, url: &str) -> Result<String, String> {
        require_https(url)?;
        if let Some(text) = self.texts.borrow().get(url) {
            return Ok(text.clone());
        }
        let text = retry(ATTEMPTS, &wait, || {
            let resp = self.follow.get(url).call().map_err(|e| describe(url, e))?;
            let mut text = String::new();
            resp.into_reader()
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

    fn redirect_location(&self, url: &str) -> Result<String, String> {
        require_https(url)?;
        if let Some(location) = self.redirects.borrow().get(url) {
            return Ok(location.clone());
        }
        let location = retry(ATTEMPTS, &wait, || {
            let resp = self
                .no_follow
                .get(url)
                .call()
                .map_err(|e| describe(url, e))?;
            resp.header("location").map(str::to_string).ok_or_else(|| {
                Failure::fatal(format!("{url} did not redirect (HTTP {})", resp.status()))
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
    ) -> Result<(), String> {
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
        (result, calls.get(), pauses.into_inner())
    }

    #[test]
    fn a_first_try_that_works_needs_no_retry() {
        let (result, calls, pauses) = run_script(3, vec![Ok("done")]);
        assert_eq!(result, Ok("done"));
        assert_eq!(calls, 1);
        assert!(pauses.is_empty());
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
        use ureq::ErrorKind::*;
        for kind in [ConnectionFailed, Dns, Io, ProxyConnect, BadStatus, HTTP] {
            assert!(transport_is_temporary(kind), "{kind:?}");
        }
        for kind in [
            InvalidUrl,
            UnknownScheme,
            InsecureRequestHttpsOnly,
            TooManyRedirects,
        ] {
            assert!(!transport_is_temporary(kind), "{kind:?}");
        }
        assert!(is_network_problem(ConnectionFailed));
        assert!(is_network_problem(Dns));
        assert!(!is_network_problem(BadStatus));
    }

    #[test]
    fn a_status_error_names_the_address_and_its_code() {
        let response = ureq::Response::new(503, "Service Unavailable", "").unwrap();
        let failure = describe("https://github.com/x", ureq::Error::Status(503, response));
        assert_eq!(failure.message, "HTTP 503 for https://github.com/x");
        assert!(failure.retry);

        let response = ureq::Response::new(404, "Not Found", "").unwrap();
        let failure = describe("https://github.com/y", ureq::Error::Status(404, response));
        assert_eq!(failure.message, "HTTP 404 for https://github.com/y");
        assert!(!failure.retry);
    }

    #[test]
    fn plain_http_is_refused() {
        assert!(require_https("https://github.com/x").is_ok());
        let err = require_https("http://github.com/x").unwrap_err();
        assert!(err.contains("non-HTTPS"), "{err}");
        let fetch = HttpFetch::new();
        assert!(fetch.get_text("http://example.com").is_err());
        assert!(fetch.redirect_location("ftp://example.com").is_err());
    }

    #[test]
    fn answers_are_remembered_for_the_rest_of_the_run() {
        let fetch = HttpFetch::new();
        fetch.texts.borrow_mut().insert(
            "https://example.test/page".to_string(),
            "cached".to_string(),
        );
        fetch.redirects.borrow_mut().insert(
            "https://example.test/latest".to_string(),
            "https://example.test/tag/1".to_string(),
        );
        // No network involved: both come from the memory.
        assert_eq!(
            fetch.get_text("https://example.test/page").unwrap(),
            "cached"
        );
        assert_eq!(
            fetch
                .redirect_location("https://example.test/latest")
                .unwrap(),
            "https://example.test/tag/1"
        );
    }
}
