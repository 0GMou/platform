//! Proves to a cloud who asks, without sending the key. Each cloud has its own way.

pub mod aws;
pub mod moment;
pub mod oracle;

use std::fmt;

/// Why something cannot be signed.
#[derive(Debug)]
pub enum Error {
    /// The system has not given a new key.
    NotMade,
    /// The key is not whole, or it is of another kind.
    BadKey(String),
}

type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::NotMade => f.write_str("RSA"),
            Error::BadKey(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Error {}
