//! A replica of the ledger that converges no matter how events arrive.
//!
//! State is the set of events received so far, keyed by their immutable id. Because
//! an event never changes and its id is unique to the device that recorded it,
//! receiving an event again changes nothing, and receiving events in a different
//! order reaches the same set. Anything derived from the ledger (totals, order
//! status) is computed from that set, never accumulated on arrival, so it cannot
//! depend on arrival order either.

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;

use ledger_core::{Event, EventId};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Replica {
    events: BTreeMap<EventId, Event>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applied {
    /// The replica had not seen this event.
    New,
    /// The replica already holds this exact event. Nothing changed.
    Duplicate,
}

/// Two different events carry the same id. Ids are minted once by one device, so this
/// means a bug or corrupted data. The replica keeps the first event and does not
/// guess which of the two is right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub kept: Event,
    pub rejected: Event,
}

impl fmt::Display for Conflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "event id {:?} arrived with two different contents",
            self.kept.id()
        )
    }
}

impl Error for Conflict {}

impl Replica {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn apply(&mut self, event: Event) -> Result<Applied, Conflict> {
        match self.events.get(&event.id()) {
            None => {
                self.events.insert(event.id(), event);
                Ok(Applied::New)
            }
            Some(&kept) if kept == event => Ok(Applied::Duplicate),
            Some(&kept) => Err(Conflict {
                kept,
                rejected: event,
            }),
        }
    }

    pub fn get(&self, id: EventId) -> Option<&Event> {
        self.events.get(&id)
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    /// Every event held, in id order. The order does not depend on arrival.
    pub fn events(&self) -> impl Iterator<Item = &Event> {
        self.events.values()
    }
}

#[cfg(test)]
mod tests {
    use ledger_core::{DeviceId, Fact, ItemId, Money, Quantity};

    use super::*;

    fn id(device: u64, sequence: u64) -> EventId {
        EventId::new(DeviceId::new(device), sequence)
    }

    fn ordered(event: EventId, item: u64) -> Event {
        Event::new(
            event,
            Fact::Ordered {
                item: ItemId::new(item),
                quantity: Quantity::new(1).unwrap(),
            },
        )
        .unwrap()
    }

    #[test]
    fn a_new_event_is_new_and_a_repeat_is_a_duplicate() {
        let mut replica = Replica::new();
        let event = ordered(id(1, 0), 7);
        assert_eq!(replica.apply(event), Ok(Applied::New));
        assert_eq!(replica.apply(event), Ok(Applied::Duplicate));
        assert_eq!(replica.len(), 1);
        assert_eq!(replica.get(id(1, 0)), Some(&event));
    }

    #[test]
    fn two_contents_under_one_id_are_a_conflict_and_the_first_is_kept() {
        let mut replica = Replica::new();
        let first = ordered(id(1, 0), 7);
        let second = ordered(id(1, 0), 8);
        replica.apply(first).unwrap();

        assert_eq!(
            replica.apply(second),
            Err(Conflict {
                kept: first,
                rejected: second
            })
        );
        assert_eq!(replica.events().copied().collect::<Vec<_>>(), vec![first]);
    }

    #[test]
    fn a_payment_for_an_order_that_has_not_arrived_is_kept() {
        let mut replica = Replica::new();
        let payment = Event::new(
            id(2, 0),
            Fact::Paid {
                order: ledger_core::OrderId::opened_by(id(1, 0)),
                amount: Money::from_minor_units(5_000),
            },
        )
        .unwrap();
        assert_eq!(replica.apply(payment), Ok(Applied::New));
        replica.apply(ordered(id(1, 0), 7)).unwrap();
        assert_eq!(replica.len(), 2);
    }

    #[test]
    fn events_are_listed_in_id_order_whatever_the_arrival_order() {
        let (a, b, c) = (
            ordered(id(1, 0), 1),
            ordered(id(1, 1), 2),
            ordered(id(2, 0), 3),
        );
        let mut replica = Replica::new();
        for event in [c, a, b] {
            replica.apply(event).unwrap();
        }
        assert_eq!(replica.events().copied().collect::<Vec<_>>(), vec![a, b, c]);
    }
}
