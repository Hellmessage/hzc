use core::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Truncated,
    OutputTooSmall,
    InvalidHeader,
    CrcMismatch,
    SizeMismatch,
    Aborted,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Error::Truncated => "truncated or malformed input",
            Error::OutputTooSmall => "output buffer too small",
            Error::InvalidHeader => "invalid aPLib header",
            Error::CrcMismatch => "CRC32 mismatch",
            Error::SizeMismatch => "decompressed size does not match header",
            Error::Aborted => "aborted by callback",
        };
        f.write_str(s)
    }
}

#[cfg(feature = "std")]
impl std::error::Error for Error {}

pub type Result<T> = core::result::Result<T, Error>;
