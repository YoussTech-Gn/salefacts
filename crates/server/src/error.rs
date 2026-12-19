use std::fmt;
use std::path::PathBuf;

use sync_engine::Conflict;

#[derive(Debug)]
pub enum Error {
    Usage,
    MissingDatabase(PathBuf),
    Sqlite(rusqlite::Error),
    Outbox(outbox::Error),
    Corrupt(&'static str),
    Conflict(Conflict),
    Bind(std::io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Usage => f.write_str(
                "Usage: server <database> [listen-address] [--device <number>]\n\
                 \n\
                 Listen address defaults to 127.0.0.1:8080.\n\
                 The database is the ledger file written by the outbox.\n\
                 --device names the events this server records (default 0). It must\n\
                 differ from every other device that syncs with this ledger.",
            ),
            Error::MissingDatabase(path) => {
                write!(f, "no ledger file at {}", path.display())
            }
            Error::Sqlite(error) => write!(f, "sqlite: {error}"),
            Error::Outbox(error) => write!(f, "{error}"),
            Error::Corrupt(reason) => write!(f, "stored event is invalid: {reason}"),
            Error::Conflict(conflict) => write!(f, "{conflict}"),
            Error::Bind(error) => write!(f, "could not listen: {error}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Sqlite(error) => Some(error),
            Error::Outbox(error) => Some(error),
            Error::Conflict(conflict) => Some(conflict),
            Error::Bind(error) => Some(error),
            _ => None,
        }
    }
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Error::Sqlite(error)
    }
}

impl From<outbox::Error> for Error {
    fn from(error: outbox::Error) -> Self {
        Error::Outbox(error)
    }
}
