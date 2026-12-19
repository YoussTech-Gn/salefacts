//! Immutable ledger events and the four order facts: ordered, paid, reserved, handed over.
//! A fifth event, stock received, belongs to no order and records units entering stock.
//!
//! Money and quantity are separate types. Nothing converts one into the other and
//! nothing compares or adds them, so a sum of "bags" and "francs" does not compile.
//!
//! ```
//! use ledger_core::{Money, Quantity};
//!
//! let paid = Money::from_minor_units(5_000);
//! let bags = Quantity::new(2).unwrap();
//! assert_eq!(paid.minor_units(), 5_000);
//! assert_eq!(bags.get(), 2);
//! ```
//!
//! ```compile_fail,E0308
//! use ledger_core::{Money, Quantity};
//! let _ = Money::from_minor_units(1) == Quantity::new(1).unwrap();
//! ```
//!
//! ```compile_fail,E0308
//! use ledger_core::{Money, Quantity};
//! let _ = Money::from_minor_units(1).checked_add(Quantity::new(1).unwrap());
//! ```
//!
//! ```compile_fail,E0277
//! use ledger_core::{Money, Quantity};
//! let _: Quantity = Money::from_minor_units(1).into();
//! ```

mod event;
mod units;

pub use event::{DeviceId, Event, EventId, EventKind, Fact, InvalidEvent, ItemId, OrderId};
pub use units::{Money, Quantity, ZeroQuantity};
