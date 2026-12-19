use std::error::Error;
use std::fmt;

use crate::{Money, Quantity};

/// Identifies the device that recorded an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DeviceId(u64);

impl DeviceId {
    pub const fn new(id: u64) -> Self {
        Self(id)
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Identifies one event: the recording device and that device's own counter.
///
/// Two devices can mint ids while disconnected without ever colliding, and a
/// resent event keeps the id it was recorded with, which is what lets a receiver
/// recognise a duplicate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EventId {
    device: DeviceId,
    sequence: u64,
}

impl EventId {
    pub const fn new(device: DeviceId, sequence: u64) -> Self {
        Self { device, sequence }
    }

    pub const fn device(self) -> DeviceId {
        self.device
    }

    pub const fn sequence(self) -> u64 {
        self.sequence
    }
}

/// What is being sold. The ledger does not interpret it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ItemId(u64);

impl ItemId {
    pub const fn new(id: u64) -> Self {
        Self(id)
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

/// An order is identified by the event that opened it, so offline devices need no
/// coordination to name their orders.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OrderId(EventId);

impl OrderId {
    pub const fn opened_by(event: EventId) -> Self {
        Self(event)
    }

    pub const fn opening_event(self) -> EventId {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EventKind {
    Ordered,
    Paid,
    Reserved,
    HandedOver,
    StockReceived,
}

/// What an event says happened. The four facts are independent: a payment says
/// nothing about stock, and a reservation says nothing about payment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Fact {
    Ordered {
        item: ItemId,
        quantity: Quantity,
    },
    Paid {
        order: OrderId,
        amount: Money,
    },
    Reserved {
        order: OrderId,
        quantity: Quantity,
    },
    HandedOver {
        order: OrderId,
        quantity: Quantity,
    },
    /// Units entered the stock of an item. The item is known to the ledger from
    /// its first such event. It belongs to no order, and it is a fact to add up,
    /// not a level to overwrite: two devices that each record one cannot
    /// disagree about which is newer.
    StockReceived {
        item: ItemId,
        quantity: Quantity,
    },
}

impl Fact {
    pub const fn kind(&self) -> EventKind {
        match self {
            Fact::Ordered { .. } => EventKind::Ordered,
            Fact::Paid { .. } => EventKind::Paid,
            Fact::Reserved { .. } => EventKind::Reserved,
            Fact::HandedOver { .. } => EventKind::HandedOver,
            Fact::StockReceived { .. } => EventKind::StockReceived,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvalidEvent {
    ZeroPayment,
}

impl fmt::Display for InvalidEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InvalidEvent::ZeroPayment => f.write_str("a payment must be for more than zero"),
        }
    }
}

impl Error for InvalidEvent {}

/// A recorded event. Once built it cannot change: fields are private and no
/// method takes `&mut self`.
///
/// Events carry no order between each other. A receiver may see a payment before
/// the order it pays for, so an event never requires its order to exist.
///
/// ```compile_fail,E0616
/// use ledger_core::*;
/// let id = EventId::new(DeviceId::new(1), 0);
/// let event = Event::new(id, Fact::Ordered { item: ItemId::new(7), quantity: Quantity::new(1).unwrap() }).unwrap();
/// let mut event = event;
/// event.id = EventId::new(DeviceId::new(2), 0);
/// ```
///
/// ```compile_fail,E0308
/// use ledger_core::*;
/// let order = OrderId::opened_by(EventId::new(DeviceId::new(1), 0));
/// let _ = Fact::Paid { order, amount: Quantity::new(1).unwrap() };
/// ```
///
/// ```compile_fail,E0308
/// use ledger_core::*;
/// let order = OrderId::opened_by(EventId::new(DeviceId::new(1), 0));
/// let _ = Fact::Reserved { order, quantity: Money::from_minor_units(1) };
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Event {
    id: EventId,
    fact: Fact,
}

impl Event {
    pub fn new(id: EventId, fact: Fact) -> Result<Self, InvalidEvent> {
        if let Fact::Paid { amount, .. } = fact
            && amount.is_zero()
        {
            return Err(InvalidEvent::ZeroPayment);
        }
        Ok(Self { id, fact })
    }

    pub const fn id(&self) -> EventId {
        self.id
    }

    pub const fn fact(&self) -> &Fact {
        &self.fact
    }

    pub const fn kind(&self) -> EventKind {
        self.fact.kind()
    }

    /// The order this event belongs to, or `None` for a stock event. An `Ordered`
    /// event opens its own order.
    pub const fn order(&self) -> Option<OrderId> {
        match self.fact {
            Fact::Ordered { .. } => Some(OrderId::opened_by(self.id)),
            Fact::Paid { order, .. }
            | Fact::Reserved { order, .. }
            | Fact::HandedOver { order, .. } => Some(order),
            Fact::StockReceived { .. } => None,
        }
    }
}
