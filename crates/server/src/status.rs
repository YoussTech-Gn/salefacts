//! Payment, reservation, and fulfillment, each computed on its own.
//!
//! Provisional orders record a payment without deciding fulfillment. Fulfillment
//! stays pending until a hand-over event is in the set. Nothing here turns a
//! missing fact into a failure, and nothing infers one fact from another.

use std::collections::BTreeMap;

use ledger_core::{Event, Fact, ItemId, Money, OrderId, Quantity};
use sync_engine::{Conflict, Replica};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OrderLine {
    pub item: ItemId,
    pub quantity: Quantity,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Payment {
    #[default]
    NotPaid,
    Paid(Money),
    /// At least one payment is recorded, and the amounts do not fit in `Money`.
    Unsummable,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reservation {
    #[default]
    NotReserved,
    Reserved(Quantity),
    Unsummable,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fulfillment {
    /// No hand-over is recorded. Pending is the provisional-order state, including
    /// when the order has a payment or a reservation.
    #[default]
    Pending,
    HandedOver(Quantity),
    Unsummable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OrderStatus {
    pub order: OrderId,
    pub line: Option<OrderLine>,
    pub payment: Payment,
    pub reservation: Reservation,
    pub fulfillment: Fulfillment,
}

/// Status of every order named by `events`.
///
/// Events are applied to a [`Replica`] first, so a repeated event counts once and
/// the totals do not depend on the order of `events`.
pub fn orders_from_events(
    events: impl IntoIterator<Item = Event>,
) -> Result<Vec<OrderStatus>, Conflict> {
    let mut replica = Replica::new();
    for event in events {
        replica.apply(event)?;
    }

    let mut orders: BTreeMap<OrderId, OrderStatus> = BTreeMap::new();
    for event in replica.events() {
        let Some(order) = event.order() else {
            continue;
        };
        let status = orders.entry(order).or_insert(OrderStatus {
            order,
            line: None,
            payment: Payment::NotPaid,
            reservation: Reservation::NotReserved,
            fulfillment: Fulfillment::Pending,
        });
        match *event.fact() {
            Fact::Ordered { item, quantity } => {
                status.line = Some(OrderLine { item, quantity });
            }
            Fact::Paid { amount, .. } => status.payment = add_money(status.payment, amount),
            Fact::Reserved { quantity, .. } => {
                status.reservation = add_quantity(status.reservation, quantity);
            }
            Fact::HandedOver { quantity, .. } => {
                status.fulfillment = add_handed(status.fulfillment, quantity);
            }
            // Stock belongs to no order, and `event.order()` skipped it above.
            Fact::StockReceived { .. } => {}
        }
    }
    Ok(orders.into_values().collect())
}

fn add_money(payment: Payment, amount: Money) -> Payment {
    match payment {
        Payment::NotPaid => Payment::Paid(amount),
        Payment::Paid(so_far) => match so_far.checked_add(amount) {
            Some(sum) => Payment::Paid(sum),
            None => Payment::Unsummable,
        },
        Payment::Unsummable => Payment::Unsummable,
    }
}

fn add_quantity(reservation: Reservation, quantity: Quantity) -> Reservation {
    match reservation {
        Reservation::NotReserved => Reservation::Reserved(quantity),
        Reservation::Reserved(so_far) => match so_far.checked_add(quantity) {
            Some(sum) => Reservation::Reserved(sum),
            None => Reservation::Unsummable,
        },
        Reservation::Unsummable => Reservation::Unsummable,
    }
}

fn add_handed(fulfillment: Fulfillment, quantity: Quantity) -> Fulfillment {
    match fulfillment {
        Fulfillment::Pending => Fulfillment::HandedOver(quantity),
        Fulfillment::HandedOver(so_far) => match so_far.checked_add(quantity) {
            Some(sum) => Fulfillment::HandedOver(sum),
            None => Fulfillment::Unsummable,
        },
        Fulfillment::Unsummable => Fulfillment::Unsummable,
    }
}

#[cfg(test)]
mod tests {
    use ledger_core::{DeviceId, EventId, ItemId};

    use super::*;

    fn event_id(device: u64, sequence: u64) -> EventId {
        EventId::new(DeviceId::new(device), sequence)
    }

    fn qty(units: u32) -> Quantity {
        Quantity::new(units).unwrap()
    }

    fn ordered(device: u64, sequence: u64, item: u64, units: u32) -> Event {
        Event::new(
            event_id(device, sequence),
            Fact::Ordered {
                item: ItemId::new(item),
                quantity: qty(units),
            },
        )
        .unwrap()
    }

    fn paid(device: u64, sequence: u64, order: Event, amount: u64) -> Event {
        Event::new(
            event_id(device, sequence),
            Fact::Paid {
                order: order.order().unwrap(),
                amount: Money::from_minor_units(amount),
            },
        )
        .unwrap()
    }

    fn reserved(device: u64, sequence: u64, order: Event, units: u32) -> Event {
        Event::new(
            event_id(device, sequence),
            Fact::Reserved {
                order: order.order().unwrap(),
                quantity: qty(units),
            },
        )
        .unwrap()
    }

    fn handed(device: u64, sequence: u64, order: Event, units: u32) -> Event {
        Event::new(
            event_id(device, sequence),
            Fact::HandedOver {
                order: order.order().unwrap(),
                quantity: qty(units),
            },
        )
        .unwrap()
    }

    #[test]
    fn a_payment_does_not_reserve_or_hand_over() {
        let order = ordered(1, 0, 7, 1);
        let payment = paid(1, 1, order, 5_000);
        let status = orders_from_events([order, payment]).unwrap();

        assert_eq!(status.len(), 1);
        assert_eq!(
            status[0].payment,
            Payment::Paid(Money::from_minor_units(5_000))
        );
        assert_eq!(status[0].reservation, Reservation::NotReserved);
        assert_eq!(status[0].fulfillment, Fulfillment::Pending);
    }

    #[test]
    fn reservation_and_hand_over_do_not_imply_payment() {
        let order = ordered(1, 0, 7, 2);
        let hold = reserved(2, 0, order, 1);
        let gave = handed(2, 1, order, 1);
        let status = orders_from_events([gave, hold, order]).unwrap();

        assert_eq!(status[0].payment, Payment::NotPaid);
        assert_eq!(status[0].reservation, Reservation::Reserved(qty(1)));
        assert_eq!(status[0].fulfillment, Fulfillment::HandedOver(qty(1)));
    }

    #[test]
    fn a_payment_seen_before_its_order_is_still_that_orders_payment() {
        let order = ordered(1, 0, 7, 1);
        let payment = paid(2, 0, order, 100);
        let early = orders_from_events([payment]).unwrap();
        let late = orders_from_events([payment, order]).unwrap();

        assert_eq!(early[0].order, order.order().unwrap());
        assert_eq!(early[0].line, None);
        assert_eq!(
            early[0].payment,
            Payment::Paid(Money::from_minor_units(100))
        );
        assert_eq!(
            late[0].line,
            Some(OrderLine {
                item: ItemId::new(7),
                quantity: qty(1)
            })
        );
        assert_eq!(late[0].payment, early[0].payment);
    }

    #[test]
    fn repeating_an_event_does_not_change_the_status() {
        let order = ordered(1, 0, 7, 1);
        let payment = paid(1, 1, order, 50);
        let once = orders_from_events([order, payment]).unwrap();
        let twice = orders_from_events([order, payment, order, payment]).unwrap();
        assert_eq!(once, twice);
    }

    #[test]
    fn separate_payments_sum_until_the_total_would_overflow() {
        let order = ordered(1, 0, 7, 1);
        let first = paid(1, 1, order, 40);
        let second = paid(1, 2, order, 2);
        let status = orders_from_events([order, first, second]).unwrap();
        assert_eq!(
            status[0].payment,
            Payment::Paid(Money::from_minor_units(42))
        );

        let huge = paid(1, 3, order, u64::MAX);
        let overflow = orders_from_events([order, first, huge]).unwrap();
        assert_eq!(overflow[0].payment, Payment::Unsummable);
    }

    #[test]
    fn two_contents_for_one_id_are_not_turned_into_a_status() {
        let first = ordered(1, 0, 7, 1);
        let second = ordered(1, 0, 8, 1);
        assert!(orders_from_events([first, second]).is_err());
    }
}
