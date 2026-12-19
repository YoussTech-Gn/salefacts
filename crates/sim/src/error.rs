use std::error::Error as StdError;
use std::fmt;

use ledger_core::{DeviceId, EventId, InvalidEvent};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    NoDevices,
    UnknownDevice(DeviceId),
    InvalidEvent(InvalidEvent),
    Conflict(EventId),
    StillPartitioned,
    PartitionLeaked,
    ScenarioFaultMissing,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NoDevices => f.write_str("a run needs at least one device"),
            Error::UnknownDevice(id) => write!(f, "device {} is not in this run", id.get()),
            Error::InvalidEvent(error) => write!(f, "{error}"),
            Error::Conflict(id) => write!(f, "event {id:?} arrived with two different contents"),
            Error::StillPartitioned => f.write_str("held events cannot sync while partitioned"),
            Error::PartitionLeaked => {
                f.write_str("a device saw another device's event while partitioned")
            }
            Error::ScenarioFaultMissing => {
                f.write_str("the scenario did not reorder and duplicate delivery")
            }
        }
    }
}

impl StdError for Error {}
