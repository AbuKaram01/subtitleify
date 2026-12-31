// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! The PO Token provider: the helper that lets yt-dlp get past YouTube's
//! "proof of origin" check.
//!
//! Not every video needs a token, so a missing provider is never fatal: the
//! checks here exist so the commands can point at the likely cause upfront
//! instead of leaving the user with a confusing "no subtitles" result.

use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use crate::core::tools;

/// Where the `bgutil-ytdlp-pot-provider` HTTP server listens by default —
/// what yt-dlp itself falls back to when no `base_url` is configured.
const SERVER_ADDRESS: &str = "127.0.0.1:4416";

/// How long to wait for the server before deciding nobody is listening.
const SERVER_PROBE_TIMEOUT: Duration = Duration::from_millis(300);

/// Whether a provider is available: the one `subtitleify setup` installs
/// (which yt-dlp runs on demand), or a server on the default port.
pub fn provider_available() -> bool {
    managed_provider_installed() || server_reachable()
}

/// Whether the provider and plugin installed by `subtitleify setup` are
/// both in place.
pub fn managed_provider_installed() -> bool {
    tools::managed_dirs().is_some_and(|dirs| tools::pot_installed(&dirs))
}

/// Best-effort, near-instant check for a provider *server* on its default
/// port.
pub fn server_reachable() -> bool {
    SERVER_ADDRESS
        .to_socket_addrs()
        .ok()
        .and_then(|mut addresses| addresses.next())
        .is_some_and(|address| TcpStream::connect_timeout(&address, SERVER_PROBE_TIMEOUT).is_ok())
}

/// The address the provider server is expected on, for messages.
pub fn server_address() -> &'static str {
    SERVER_ADDRESS
}
