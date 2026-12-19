//! Stock on hand and the at-risk view, both derived from recorded events.
//!
//! Stock is a fact in the ledger: `StockReceived` events are added up and the
//! units already handed over are taken away. Nothing here is stored or adjusted,
//! so replicas holding the same events agree, whatever order the events arrived in.
//!
//! The at-risk view follows rule 5 of `docs/decisions.md`: when the pending
//! orders for an item together ask for more than its stock, every one of them is
//! flagged and none is treated as first.

use std::collections::{BTreeMap, BTreeSet};

use ledger_core::{Event, Fact, ItemId, OrderId};
use sync_engine::{Conflict, Replica};

use crate::status::{Fulfillment, OrderStatus};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stock {
    received: BTreeMap<ItemId, u64>,
    handed_over: BTreeMap<ItemId, u64>,
}

impl Stock {
    /// Stock for `events`. `orders` must be the statuses derived from the same
    /// events: they say which item each hand-over took units from. A hand-over
    /// whose order has not arrived has no known item and takes nothing away yet.
    pub fn from_events(
        events: impl IntoIterator<Item = Event>,
        orders: &[OrderStatus],
    ) -> Result<Self, Conflict> {
        let mut replica = Replica::new();
        for event in events {
            replica.apply(event)?;
        }
        let mut stock = Stock::default();
        for event in replica.events() {
            if let Fact::StockReceived { item, quantity } = *event.fact() {
                let total = stock.received.entry(item).or_default();
                *total = total.saturating_add(u64::from(quantity.get()));
            }
        }
        for order in orders {
            let Some(line) = order.line else { continue };
            let taken = match order.fulfillment {
                Fulfillment::Pending => continue,
                Fulfillment::HandedOver(quantity) => u64::from(quantity.get()),
                Fulfillment::Unsummable => u64::MAX,
            };
            let total = stock.handed_over.entry(line.item).or_default();
            *total = total.saturating_add(taken);
        }
        Ok(stock)
    }

    /// An item is known once any stock was received for it.
    pub fn knows(&self, item: ItemId) -> bool {
        self.received.contains_key(&item)
    }

    /// Units received minus units handed over, never below zero. An item nobody
    /// received stock for has zero here, so use [`Stock::knows`] to tell it apart.
    pub fn on_hand(&self, item: ItemId) -> u64 {
        let received = self.received.get(&item).copied().unwrap_or(0);
        let taken = self.handed_over.get(&item).copied().unwrap_or(0);
        received.saturating_sub(taken)
    }

    /// Pending orders of an item whose total request exceeds its stock. Orders
    /// already handed over no longer compete, and orders whose opening event has
    /// not arrived have no item to compete for.
    pub fn at_risk(&self, orders: &[OrderStatus]) -> BTreeSet<OrderId> {
        let pending = || {
            orders
                .iter()
                .filter(|order| order.fulfillment == Fulfillment::Pending)
                .filter_map(|order| order.line.map(|line| (order.order, line)))
        };
        let mut asked: BTreeMap<ItemId, u64> = BTreeMap::new();
        for (_, line) in pending() {
            let total = asked.entry(line.item).or_default();
            *total = total.saturating_add(u64::from(line.quantity.get()));
        }
        pending()
            .filter(|(_, line)| asked[&line.item] > self.on_hand(line.item))
            .map(|(order, _)| order)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use ledger_core::{DeviceId, EventId, Money, Quantity};

    use super::*;
    use crate::status::orders_from_events;

    fn id(device: u64, sequence: u64) -> EventId {
        EventId::new(DeviceId::new(device), sequence)
    }

    fn qty(units: u32) -> Quantity {
        Quantity::new(units).unwrap()
    }

    fn received(device: u64, sequence: u64, item: u64, units: u32) -> Event {
        Event::new(
            id(device, sequence),
            Fact::StockReceived {
                item: ItemId::new(item),
                quantity: qty(units),
            },
        )
        .unwrap()
    }

    fn ordered(device: u64, sequence: u64, item: u64, units: u32) -> Event {
        Event::new(
            id(device, sequence),
            Fact::Ordered {
                item: ItemId::new(item),
                quantity: qty(units),
            },
        )
        .unwrap()
    }

    fn handed(device: u64, sequence: u64, order: Event, units: u32) -> Event {
        Event::new(
            id(device, sequence),
            Fact::HandedOver {
                order: order.order().unwrap(),
                quantity: qty(units),
            },
        )
        .unwrap()
    }

    fn derive(events: &[Event]) -> (Vec<OrderStatus>, Stock) {
        let orders = orders_from_events(events.iter().copied()).unwrap();
        let stock = Stock::from_events(events.iter().copied(), &orders).unwrap();
        (orders, stock)
    }

    #[test]
    fn received_units_add_up_and_repeats_and_order_do_not_matter() {
        let (a, b) = (received(1, 0, 7, 2), received(2, 0, 7, 3));
        let (_, once) = derive(&[a, b]);
        let (_, shuffled) = derive(&[b, a, b, a]);
        assert_eq!(once.on_hand(ItemId::new(7)), 5);
        assert_eq!(once, shuffled);
    }

    #[test]
    fn an_item_is_known_only_after_stock_was_received_for_it() {
        let (_, stock) = derive(&[received(1, 0, 7, 1), ordered(1, 1, 8, 1)]);
        assert!(stock.knows(ItemId::new(7)));
        assert!(
            !stock.knows(ItemId::new(8)),
            "an order does not make an item"
        );
        assert_eq!(stock.on_hand(ItemId::new(8)), 0);
    }

    #[test]
    fn a_handed_over_order_takes_its_units_out_of_stock_but_the_item_stays_known() {
        let order = ordered(1, 1, 7, 2);
        let (_, stock) = derive(&[received(1, 0, 7, 2), order, handed(1, 2, order, 2)]);
        assert!(stock.knows(ItemId::new(7)));
        assert_eq!(stock.on_hand(ItemId::new(7)), 0);
    }

    #[test]
    fn handing_over_more_than_was_received_stops_at_zero() {
        let order = ordered(1, 1, 7, 5);
        let (_, stock) = derive(&[received(1, 0, 7, 1), order, handed(1, 2, order, 5)]);
        assert_eq!(stock.on_hand(ItemId::new(7)), 0);
    }

    #[test]
    fn a_hand_over_before_its_order_arrives_takes_nothing_yet() {
        let order = ordered(2, 0, 7, 1);
        let early = [received(1, 0, 7, 1), handed(2, 1, order, 1)];
        let (_, stock) = derive(&early);
        assert_eq!(stock.on_hand(ItemId::new(7)), 1);
        let late = [early[0], early[1], order];
        let (_, stock) = derive(&late);
        assert_eq!(stock.on_hand(ItemId::new(7)), 0);
    }

    #[test]
    fn the_last_unit_ordered_twice_flags_both_and_neither_is_first() {
        let (first, second) = (ordered(1, 0, 7, 1), ordered(2, 0, 7, 1));
        let (orders, stock) = derive(&[received(3, 0, 7, 1), first, second]);
        assert_eq!(
            stock.at_risk(&orders),
            BTreeSet::from([first.order().unwrap(), second.order().unwrap()])
        );
    }

    #[test]
    fn one_order_within_stock_is_not_flagged() {
        let (orders, stock) = derive(&[received(3, 0, 7, 1), ordered(1, 0, 7, 1)]);
        assert!(stock.at_risk(&orders).is_empty());
    }

    #[test]
    fn only_orders_of_the_short_item_are_flagged() {
        let (short, fine) = (ordered(1, 0, 7, 2), ordered(1, 1, 8, 1));
        let (orders, stock) = derive(&[received(3, 0, 7, 1), received(3, 1, 8, 5), short, fine]);
        assert_eq!(
            stock.at_risk(&orders),
            BTreeSet::from([short.order().unwrap()])
        );
    }

    #[test]
    fn a_handed_over_order_no_longer_competes() {
        // Two units were received, one order took one, and one unit is left for
        // the other pending order.
        let (done, waiting) = (ordered(1, 0, 7, 1), ordered(2, 0, 7, 1));
        let (orders, stock) = derive(&[received(3, 0, 7, 2), done, waiting, handed(1, 1, done, 1)]);
        assert!(stock.at_risk(&orders).is_empty());
    }

    #[test]
    fn an_order_for_an_item_with_no_stock_is_flagged() {
        let order = ordered(1, 0, 9, 1);
        let (orders, stock) = derive(&[order]);
        assert_eq!(
            stock.at_risk(&orders),
            BTreeSet::from([order.order().unwrap()])
        );
    }

    #[test]
    fn payment_and_reservation_do_not_change_stock_or_risk() {
        let order = ordered(1, 0, 7, 2);
        let paid = Event::new(
            id(1, 1),
            Fact::Paid {
                order: order.order().unwrap(),
                amount: Money::from_minor_units(100),
            },
        )
        .unwrap();
        let reserved = Event::new(
            id(1, 2),
            Fact::Reserved {
                order: order.order().unwrap(),
                quantity: qty(2),
            },
        )
        .unwrap();
        let (orders, stock) = derive(&[received(3, 0, 7, 1), order, paid, reserved]);
        assert_eq!(stock.on_hand(ItemId::new(7)), 1);
        assert_eq!(
            stock.at_risk(&orders),
            BTreeSet::from([order.order().unwrap()])
        );
    }
}
