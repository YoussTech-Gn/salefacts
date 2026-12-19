//! Deterministic simulator: devices, partitions, reordering, duplication, seeded.
//!
//! A run is a function of its seed. The simulator reads no clock and draws no
//! unseeded randomness. The same seed records the same events and delivers them
//! in the same order, including the same duplicates.

mod error;
mod rng;
mod scenario;
mod sim;

pub use error::Error;
pub use scenario::{ScenarioResult, one_unit_two_devices};
pub use sim::{Delivery, Device, Simulator, Step, Trace};
