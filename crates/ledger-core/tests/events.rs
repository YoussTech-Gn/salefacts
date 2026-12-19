use std::collections::HashSet;

use ledger_core::{
    DeviceId, Event, EventId, EventKind, Fact, InvalidEvent, ItemId, Money, OrderId, Quantity,
};

fn id(device: u64, sequence: u64) -> EventId {
    EventId::new(DeviceId::new(device), sequence)
}

fn qty(n: u32) -> Quantity {
    Quantity::new(n).unwrap()
}

fn ordered(event: EventId) -> Event {
    Event::new(
        event,
        Fact::Ordered {
            item: ItemId::new(7),
            quantity: qty(1),
        },
    )
    .unwrap()
}

fn paid(event: EventId, order: OrderId, minor_units: u64) -> Result<Event, InvalidEvent> {
    Event::new(
        event,
        Fact::Paid {
            order,
            amount: Money::from_minor_units(minor_units),
        },
    )
}

#[test]
fn the_four_facts_are_four_distinct_event_kinds() {
    let opened = ordered(id(1, 0));
    let order = opened.order().unwrap();
    let reserved = Event::new(
        id(1, 1),
        Fact::Reserved {
            order,
            quantity: qty(1),
        },
    )
    .unwrap();
    let handed_over = Event::new(
        id(1, 2),
        Fact::HandedOver {
            order,
            quantity: qty(1),
        },
    )
    .unwrap();
    let payment = paid(id(1, 3), order, 5_000).unwrap();

    let kinds: HashSet<EventKind> = [opened, payment, reserved, handed_over]
        .iter()
        .map(Event::kind)
        .collect();

    assert_eq!(
        kinds,
        HashSet::from([
            EventKind::Ordered,
            EventKind::Paid,
            EventKind::Reserved,
            EventKind::HandedOver,
        ])
    );
}

#[test]
fn every_event_of_an_order_names_the_same_order() {
    let opened = ordered(id(1, 0));
    let order = opened.order().unwrap();
    let payment = paid(id(2, 0), order, 100).unwrap();
    let reserved = Event::new(
        id(2, 1),
        Fact::Reserved {
            order,
            quantity: qty(1),
        },
    )
    .unwrap();

    assert_eq!(order.opening_event(), opened.id());
    assert_eq!(payment.order().unwrap(), order);
    assert_eq!(reserved.order().unwrap(), order);
}

#[test]
fn orders_opened_on_different_devices_never_collide() {
    assert_ne!(
        ordered(id(1, 0)).order().unwrap(),
        ordered(id(2, 0)).order().unwrap()
    );
    assert_ne!(
        ordered(id(1, 0)).order().unwrap(),
        ordered(id(1, 1)).order().unwrap()
    );
}

#[test]
fn a_payment_for_nothing_is_rejected() {
    let order = ordered(id(1, 0)).order().unwrap();
    assert_eq!(paid(id(1, 1), order, 0), Err(InvalidEvent::ZeroPayment));
    assert!(paid(id(1, 1), order, 1).is_ok());
}

#[test]
fn a_payment_does_not_need_its_order_to_have_arrived() {
    let order_opened_elsewhere = OrderId::opened_by(id(9, 41));
    let payment = paid(id(1, 0), order_opened_elsewhere, 100).unwrap();
    assert_eq!(payment.order().unwrap(), order_opened_elsewhere);
}

#[test]
fn two_identical_payments_are_two_events_but_a_resent_event_is_one() {
    let order = ordered(id(1, 0)).order().unwrap();
    let first = paid(id(1, 1), order, 5_000).unwrap();
    let second_customer_same_amount = paid(id(2, 0), order, 5_000).unwrap();
    let resent = first;

    let received: HashSet<Event> = [first, second_customer_same_amount, resent]
        .into_iter()
        .collect();

    assert_eq!(received.len(), 2);
}

#[test]
fn event_ids_sort_by_device_then_sequence() {
    let mut ids = vec![id(2, 0), id(1, 5), id(1, 2)];
    ids.sort();
    assert_eq!(ids, vec![id(1, 2), id(1, 5), id(2, 0)]);
}

#[test]
fn a_stock_event_belongs_to_no_order_and_keeps_its_kind() {
    let event = Event::new(
        id(1, 0),
        Fact::StockReceived {
            item: ItemId::new(7),
            quantity: qty(3),
        },
    )
    .unwrap();

    assert_eq!(event.order(), None);
    assert_eq!(event.kind(), EventKind::StockReceived);
}

#[test]
fn every_order_fact_names_its_order() {
    let opened = ordered(id(1, 0));
    assert_eq!(opened.order(), Some(OrderId::opened_by(id(1, 0))));
}
