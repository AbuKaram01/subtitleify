// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! The error type shared by the whole crate.
//!
//! An [`Error`] is a message written for the person running the command,
//! optionally chained to the lower-level error that caused it. Use
//! [`Context`] to add that message while propagating with `?`:
//!
//! ```ignore
//! let text = fs::read_to_string(path).context("Could not read the settings")?;
//! ```

use std::error::Error as StdError;
use std::fmt;
use std::io;

type Source = Box<dyn StdError + Send + Sync + 'static>;

/// A failure, described for the user and optionally chained to its cause.
#[derive(Debug)]
pub struct Error {
    message: String,
    source: Option<Source>,
}

/// `Result` with the crate's [`Error`] as the default error type.
pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    /// An error with just a message.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            source: None,
        }
    }

    /// An error with a message and the error that caused it. Both are shown,
    /// separated by a colon.
    pub fn with_source(message: impl Into<String>, source: impl Into<Source>) -> Self {
        Self {
            message: message.into(),
            source: Some(source.into()),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.source {
            Some(source) => write!(f, "{}: {source}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl StdError for Error {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        self.source.as_deref().map(|source| source as _)
    }
}

impl From<String> for Error {
    fn from(message: String) -> Self {
        Self::new(message)
    }
}

impl From<&str> for Error {
    fn from(message: &str) -> Self {
        Self::new(message)
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::new(error.to_string())
    }
}

/// Adds a user-facing message to the error of a `Result` (or turns a `None`
/// into an error), keeping the original error as the cause.
pub trait Context<T> {
    /// Wraps the error in a new one that says `message`.
    fn context(self, message: impl Into<String>) -> Result<T>;

    /// Like [`Context::context`], but builds the message only on failure.
    fn with_context<M: Into<String>>(self, message: impl FnOnce() -> M) -> Result<T>;
}

impl<T, E: StdError + Send + Sync + 'static> Context<T> for std::result::Result<T, E> {
    fn context(self, message: impl Into<String>) -> Result<T> {
        self.map_err(|source| Error::with_source(message, source))
    }

    fn with_context<M: Into<String>>(self, message: impl FnOnce() -> M) -> Result<T> {
        self.map_err(|source| Error::with_source(message(), source))
    }
}

impl<T> Context<T> for Option<T> {
    fn context(self, message: impl Into<String>) -> Result<T> {
        self.ok_or_else(|| Error::new(message))
    }

    fn with_context<M: Into<String>>(self, message: impl FnOnce() -> M) -> Result<T> {
        self.ok_or_else(|| Error::new(message()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_chains_the_cause_after_the_message() {
        let failed: std::result::Result<(), io::Error> =
            Err(io::Error::new(io::ErrorKind::NotFound, "gone"));
        let error = failed.context("Could not open the file").unwrap_err();
        assert_eq!(error.to_string(), "Could not open the file: gone");
        assert!(error.source().is_some());
    }

    #[test]
    fn a_missing_option_becomes_an_error_with_the_message() {
        let none: Option<u8> = None;
        assert_eq!(
            none.context("nothing there").unwrap_err().to_string(),
            "nothing there"
        );
        assert_eq!(Some(7).context("unused").unwrap(), 7);
    }
}
