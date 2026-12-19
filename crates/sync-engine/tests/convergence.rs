//! Properties of `Replica`, written from the task's acceptance criteria:
//! applying an event twice equals applying it once, and delivery order does not
//! change the final state.
//!
//! Each property runs under many fixed seeds. A failure names the seed and the
//! shrunk input. Run one seed again with `SYNC_ENGINE_SEED=<n> cargo test -p sync-engine`.

use std::collections::BTreeSet;

use ledger_core::{DeviceId, Event, EventId, Fact, ItemId, Money, OrderId, Quantity};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed, TestError, TestRunner};
use sync_engine::{Applied, Replica};

const SEEDS: u64 = 64;
const CASES_PER_SEED: u32 = 32;

fn check<S: Strategy>(
    property: &str,
    strategy: S,
    test: impl Fn(S::Value) -> Result<(), TestCaseError>,
) where
    S::Value: std::fmt::Debug,
{
    let seeds: Vec<u64> = match std::env::var("SYNC_ENGINE_SEED") {
        Ok(one) => vec![one.parse().expect("SYNC_ENGINE_SEED must be a number")],
        Err(_) => (0..SEEDS).collect(),
    };
    for seed in seeds {
        let mut runner = TestRunner::new(Config {
            cases: CASES_PER_SEED,
            rng_seed: RngSeed::Fixed(seed),
            failure_persistence: None,
            ..Config::default()
        });
        if let Err(failure) = runner.run(&strategy, &test) {
            match failure {
                TestError::Fail(reason, input) => panic!(
                    "property `{property}` failed\n  seed: {seed}\n  reason: {reason}\n  shrunk input: {input:#?}"
                ),
                TestError::Abort(reason) => {
                    panic!("property `{property}` aborted\n  seed: {seed}\n  reason: {reason}")
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
struct Spec {
    kind: u8,
    device: u64,
    order_pick: usize,
    dangling: bool,
    quantity: u32,
    amount: u64,
}

fn spec() -> impl Strategy<Value = Spec> {
    (
        0u8..4,
        1u64..4,
        any::<usize>(),
        any::<bool>(),
        1u32..5,
        1u64..10_000,
    )
        .prop_map(
            |(kind, device, order_pick, dangling, quantity, amount)| Spec {
                kind,
                device,
                order_pick,
                dangling,
                quantity,
                amount,
            },
        )
}

/// Builds valid events with unique ids. A device's sequence is the event's index, so
/// ids are unique across the list. Non-order events refer to an earlier order, or to
/// an order that never appears in the list.
fn build(specs: &[Spec]) -> Vec<Event> {
    let mut events: Vec<Event> = Vec::new();
    let mut orders: Vec<OrderId> = Vec::new();
    for (index, s) in specs.iter().enumerate() {
        let event_id = EventId::new(DeviceId::new(s.device), index as u64);
        let quantity = Quantity::new(s.quantity).unwrap();
        let order = if orders.is_empty() || s.dangling {
            OrderId::opened_by(EventId::new(DeviceId::new(99), s.order_pick as u64))
        } else {
            orders[s.order_pick % orders.len()]
        };
        let fact = match s.kind {
            0 => Fact::Ordered {
                item: ItemId::new(s.amount),
                quantity,
            },
            1 => Fact::Paid {
                order,
                amount: Money::from_minor_units(s.amount),
            },
            2 => Fact::Reserved { order, quantity },
            _ => Fact::HandedOver { order, quantity },
        };
        let event = Event::new(event_id, fact).unwrap();
        if event.kind() == ledger_core::EventKind::Ordered {
            orders.push(event.order().unwrap());
        }
        events.push(event);
    }
    events
}

fn events() -> impl Strategy<Value = Vec<Event>> {
    prop::collection::vec(spec(), 0..12).prop_map(|specs| build(&specs))
}

fn deliver(events: impl IntoIterator<Item = Event>) -> Replica {
    let mut replica = Replica::new();
    for event in events {
        replica.apply(event).expect("distinct ids never conflict");
    }
    replica
}

#[test]
fn applying_an_event_twice_equals_applying_it_once() {
    check(
        "twice equals once",
        (events(), prop::collection::vec(any::<usize>(), 0..24)),
        |(events, picks)| {
            let once = deliver(events.iter().copied());

            let mut deliveries: Vec<Event> = if events.is_empty() {
                Vec::new()
            } else {
                picks.iter().map(|p| events[p % events.len()]).collect()
            };
            deliveries.extend(events.iter().copied());

            let mut replica = Replica::new();
            let mut seen = BTreeSet::new();
            for event in deliveries {
                let expected = if seen.insert(event.id()) {
                    Applied::New
                } else {
                    Applied::Duplicate
                };
                prop_assert_eq!(replica.apply(event).unwrap(), expected);
            }

            prop_assert_eq!(replica, once);
            Ok(())
        },
    );
}

#[test]
fn delivery_order_does_not_change_the_final_state() {
    check(
        "order independence",
        events().prop_flat_map(|events| {
            let n = events.len();
            (Just(events.clone()), Just(events).prop_shuffle(), 0..=n)
        }),
        |(in_order, shuffled, cut)| {
            let reference = deliver(in_order.iter().copied());
            prop_assert_eq!(deliver(shuffled.iter().copied()), reference.clone());

            let reversed = deliver(in_order.iter().rev().copied());
            prop_assert_eq!(reversed, reference.clone());

            // Two replicas that each saw a different part and then received the
            // other's part, in opposite orders, agree.
            let (head, tail) = shuffled.split_at(cut);
            let one = deliver(head.iter().chain(tail).copied());
            let other = deliver(tail.iter().chain(head).copied());
            prop_assert_eq!(one, other);
            Ok(())
        },
    );
}

#[test]
fn every_recorded_payment_is_held_exactly_once_however_it_arrives() {
    check(
        "payments held once",
        events().prop_flat_map(|events| {
            let n = events.len();
            (
                Just(events.clone()),
                Just(events).prop_shuffle(),
                prop::collection::vec(0..n.max(1), 0..12),
            )
        }),
        |(events, shuffled, repeats)| {
            let mut replica = Replica::new();
            for event in shuffled.iter().copied() {
                replica.apply(event).unwrap();
            }
            for pick in repeats {
                if let Some(event) = events.get(pick) {
                    replica.apply(*event).unwrap();
                }
            }

            for payment in events
                .iter()
                .filter(|e| e.kind() == ledger_core::EventKind::Paid)
            {
                let held = replica.events().filter(|e| e.id() == payment.id()).count();
                prop_assert_eq!(held, 1);
                prop_assert_eq!(replica.get(payment.id()), Some(payment));
            }
            prop_assert_eq!(replica.len(), events.len());
            Ok(())
        },
    );
}

#[test]
fn two_contents_under_one_id_are_refused_and_the_first_to_arrive_is_kept() {
    check(
        "conflict",
        (events(), 1u64..10_000, 1u64..10_000),
        |(events, first_amount, second_amount)| {
            prop_assume!(first_amount != second_amount);
            let id = EventId::new(DeviceId::new(77), 0);
            let order = OrderId::opened_by(EventId::new(DeviceId::new(99), 0));
            let paid = |amount| {
                Event::new(
                    id,
                    Fact::Paid {
                        order,
                        amount: Money::from_minor_units(amount),
                    },
                )
                .unwrap()
            };
            let (a, b) = (paid(first_amount), paid(second_amount));

            for (first, second) in [(a, b), (b, a)] {
                let mut replica = deliver(events.iter().copied());
                prop_assert_eq!(replica.apply(first), Ok(Applied::New));
                let before = replica.clone();

                let conflict = replica.apply(second).unwrap_err();
                prop_assert_eq!((conflict.kept, conflict.rejected), (first, second));
                prop_assert_eq!(&replica, &before);
                prop_assert_eq!(replica.get(id), Some(&first));
            }
            Ok(())
        },
    );
}
