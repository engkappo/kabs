use std::fmt;

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    /// The archive is damaged or is not what it claims to be.
    Corrupt(String),
    PasswordRequired,
    WrongPassword,
    Cancelled,
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub(crate) fn corrupt(msg: impl Into<String>) -> Self {
        Error::Corrupt(msg.into())
    }

    pub(crate) fn other(msg: impl fmt::Display) -> Self {
        Error::Other(msg.to_string())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Corrupt(m) => write!(f, "archive is damaged: {m}"),
            Error::PasswordRequired => write!(f, "this archive is encrypted; a password is needed"),
            Error::WrongPassword => write!(f, "wrong password, or the archive is damaged"),
            Error::Cancelled => write!(f, "cancelled"),
            Error::Other(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}
