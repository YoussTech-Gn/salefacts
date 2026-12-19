//! Property tests over generated simulator runs.
//!
//! The expectations come from `docs/decisions.md` (DS-1) and `docs/TASKS.md`
//! (DS-6), not from what the simulator happens to do. They are computed from the
//! list of events the test itself recorded, never from a replica, so a replica
//! that loses, invents or repeats an event cannot make the check agree with it.
//!
//! The ledger has no stock and no "at risk" view yet. Stock is therefore a
//! parameter of each generated run, and `at_risk` below is a reference
//! derivation of rule 5. When the product grows a real derivation, it should be
//! compared against this one instead of replacing it.
//!
//! A failing run prints its seed. Replay one seed with
//! `SIM_PROPERTY_SEED=<seed> cargo test -p sim --test properties`, or change the
//! number of generated runs with `SIM_PROPERTY_RUNS=<count>`.

use std::collections::{BTreeMap, BTreeSet};

use ledger_core::{DeviceId, Event, EventId, EventKind, Fact, ItemId, Money, OrderId, Quantity};
use sim::{Simulator, Step};

const DEFAULT_RUNS: u64 = 300;

/// SplitMix64. Kept separate from the simulator's own generator so the shape of
/// a generated run does not depend on simulator internals.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform value in `low..=high`.
    fn range(&mut self, low: u64, high: u64) -> u64 {
        low + self.next() % (high - low + 1)
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.range(1, 100) <= percent
    }
}

/// What the test knows about a run from its own bookkeeping.
struct Run {
    sim: Simulator,
    recorded: Vec<Event>,
    stock: BTreeMap<ItemId, u32>,
}

fn quantity(units: u64) -> Quantity {
    Quantity::new(u32::try_from(units).expect("generated quantity fits u32"))
        .expect("generated quantity is at least one")
}

fn generate(seed: u64) -> Result<Run, String> {
    let mut rng = Rng(seed);
    let device_count = rng.range(2, 4);
    let item_count = rng.range(1, 3);
    // Some runs never record a reservation or hand-over, so "nothing reserved
    // unless an event says so" is also checked where no such event exists.
    let allow_stock_events = rng.chance(50);

    let stock: BTreeMap<ItemId, u32> = (1..=item_count)
        .map(|item| (ItemId::new(item), rng.range(1, 4) as u32))
        .collect();
    let items: Vec<ItemId> = stock.keys().copied().collect();

    let mut sim = Simulator::new(seed, device_count).map_err(|e| format!("new: {e}"))?;
    let devices: Vec<DeviceId> = sim.devices().iter().map(|d| d.id()).collect();
    let mut recorded = Vec::new();
    let mut partitioned = false;

    for _ in 0..rng.range(4, 30) {
        let device = devices[rng.range(0, device_count - 1) as usize];
        match rng.range(0, 9) {
            0..=3 => {
                let item = items[rng.range(0, item_count - 1) as usize];
                let amount = Money::from_minor_units(rng.range(1, 10_000));
                let (order, payment) = sim
                    .sell(device, item, quantity(rng.range(1, 3)), amount)
                    .map_err(|e| format!("sell: {e}"))?;
                recorded.extend([order, payment]);
            }
            4 if !partitioned => {
                sim.partition();
                partitioned = true;
            }
            5 if partitioned => {
                sim.reconnect();
                sim.sync().map_err(|e| format!("sync: {e}"))?;
                partitioned = false;
            }
            6..=9 => {
                // Act only on orders this device has already seen, as a real
                // device would.
                let known: Vec<(OrderId, Quantity)> = sim
                    .device(device)
                    .expect("device exists")
                    .replica()
                    .events()
                    .filter_map(|event| match event.fact() {
                        Fact::Ordered { quantity, .. } => Some((event.order().unwrap(), *quantity)),
                        _ => None,
                    })
                    .collect();
                if known.is_empty() {
                    continue;
                }
                let (order, ordered) = known[rng.range(0, known.len() as u64 - 1) as usize];
                let fact = match rng.range(0, 2) {
                    0 => Fact::Paid {
                        order,
                        amount: Money::from_minor_units(rng.range(1, 10_000)),
                    },
                    1 if allow_stock_events => Fact::Reserved {
                        order,
                        quantity: ordered,
                    },
                    2 if allow_stock_events => Fact::HandedOver {
                        order,
                        quantity: ordered,
                    },
                    _ => continue,
                };
                let event = sim
                    .record(device, fact)
                    .map_err(|e| format!("record: {e}"))?;
                recorded.push(event);
            }
            _ => {}
        }
    }

    if partitioned {
        sim.reconnect();
    }
    sim.sync().map_err(|e| format!("final sync: {e}"))?;

    Ok(Run {
        sim,
        recorded,
        stock,
    })
}

/// What an order looks like when read from a set of events. Payment,
/// reservation and fulfillment are separate fields because they are separate
/// facts.
#[derive(Clone, Debug, PartialEq, Eq)]
struct OrderView {
    item: ItemId,
    quantity: Quantity,
    paid_minor_units: u64,
    reserved: bool,
    handed_over: bool,
}

fn orders<'a>(
    events: impl IntoIterator<Item = &'a Event>,
) -> Result<BTreeMap<OrderId, OrderView>, String> {
    let events: Vec<&Event> = events.into_iter().collect();
    let mut views = BTreeMap::new();
    for event in &events {
        if let Fact::Ordered { item, quantity } = event.fact() {
            views.insert(
                event.order().unwrap(),
                OrderView {
                    item: *item,
                    quantity: *quantity,
                    paid_minor_units: 0,
                    reserved: false,
                    handed_over: false,
                },
            );
        }
    }
    for event in &events {
        let unknown = || format!("event {:?} refers to an order nobody recorded", event.id());
        match event.fact() {
            // The simulator records no stock events, and stock is a run parameter here.
            Fact::Ordered { .. } | Fact::StockReceived { .. } => {}
            Fact::Paid { order, amount } => {
                let view = views.get_mut(order).ok_or_else(unknown)?;
                view.paid_minor_units += amount.minor_units();
            }
            Fact::Reserved { order, .. } => {
                views.get_mut(order).ok_or_else(unknown)?.reserved = true
            }
            Fact::HandedOver { order, .. } => {
                views.get_mut(order).ok_or_else(unknown)?.handed_over = true;
            }
        }
    }
    Ok(views)
}

/// Rule 5 of DS-1: when the pending orders for an item together ask for more
/// than its stock, every one of them is flagged. None is treated as first.
fn at_risk(
    views: &BTreeMap<OrderId, OrderView>,
    stock: &BTreeMap<ItemId, u32>,
) -> BTreeSet<OrderId> {
    let mut asked: BTreeMap<ItemId, u64> = BTreeMap::new();
    for view in views.values().filter(|view| !view.handed_over) {
        *asked.entry(view.item).or_default() += u64::from(view.quantity.get());
    }
    views
        .iter()
        .filter(|(_, view)| !view.handed_over)
        .filter(|(_, view)| asked[&view.item] > u64::from(stock[&view.item]))
        .map(|(order, _)| *order)
        .collect()
}

fn check(run: &Run) -> Result<(), String> {
    let expected_ids: BTreeSet<EventId> = run.recorded.iter().map(Event::id).collect();
    if expected_ids.len() != run.recorded.len() {
        return Err("the test recorded two events under one id".into());
    }
    let expected_views = orders(run.recorded.iter())?;
    let expected_risk = at_risk(&expected_views, &run.stock);
    let recorded_payments: Vec<&Event> = run
        .recorded
        .iter()
        .filter(|event| event.kind() == EventKind::Paid)
        .collect();
    let recorded_total: u64 = recorded_payments
        .iter()
        .map(|event| match event.fact() {
            Fact::Paid { amount, .. } => amount.minor_units(),
            _ => unreachable!("filtered to payments"),
        })
        .sum();

    let first = run.sim.devices().first().expect("at least one device");
    for device in run.sim.devices() {
        let replica = device.replica();
        let who = device.id().get();

        // Replicas converge.
        if replica != first.replica() {
            return Err(format!(
                "device {who} differs from device {}",
                first.id().get()
            ));
        }

        // Nothing lost, nothing invented, nothing repeated. The replica is
        // keyed by id, so a repeat would show up as a different length.
        let held: BTreeSet<EventId> = replica.events().map(Event::id).collect();
        if replica.len() != run.recorded.len() || held != expected_ids {
            return Err(format!(
                "device {who} holds {} events, {} were recorded",
                replica.len(),
                run.recorded.len()
            ));
        }
        for event in replica.events() {
            if !run.recorded.contains(event) {
                return Err(format!(
                    "device {who} holds an event nobody recorded: {event:?}"
                ));
            }
        }

        // Every recorded payment survives exactly once, with its amount.
        let payments: Vec<&Event> = replica
            .events()
            .filter(|event| event.kind() == EventKind::Paid)
            .collect();
        let total: u64 = payments
            .iter()
            .map(|event| match event.fact() {
                Fact::Paid { amount, .. } => amount.minor_units(),
                _ => unreachable!("filtered to payments"),
            })
            .sum();
        if payments.len() != recorded_payments.len() || total != recorded_total {
            return Err(format!(
                "device {who} holds {} payments worth {total}, {} worth {recorded_total} were recorded",
                payments.len(),
                recorded_payments.len()
            ));
        }

        // Every order is recorded, and each of the three facts shows only
        // what an event said. Nothing is reserved or handed over by default.
        let views = orders(replica.events())?;
        if views != expected_views {
            return Err(format!(
                "device {who} reads orders differently from the record"
            ));
        }
        for event in &run.recorded {
            if event.kind() == EventKind::Ordered && !views.contains_key(&event.order().unwrap()) {
                return Err(format!("order {:?} is missing on device {who}", event.id()));
            }
        }
        let reserved_events = run.recorded.iter().any(|e| e.kind() == EventKind::Reserved);
        let handed_events = run
            .recorded
            .iter()
            .any(|e| e.kind() == EventKind::HandedOver);
        if !reserved_events && views.values().any(|view| view.reserved) {
            return Err(format!(
                "device {who} shows a reservation no event recorded"
            ));
        }
        if !handed_events && views.values().any(|view| view.handed_over) {
            return Err(format!("device {who} shows a hand-over no event recorded"));
        }

        // After sync, orders beyond stock are flagged, all of them.
        if at_risk(&views, &run.stock) != expected_risk {
            return Err(format!("device {who} flags different orders at risk"));
        }
    }
    Ok(())
}

fn seeds() -> Vec<u64> {
    if let Ok(seed) = std::env::var("SIM_PROPERTY_SEED") {
        return vec![seed.parse().expect("SIM_PROPERTY_SEED is a u64")];
    }
    let runs = std::env::var("SIM_PROPERTY_RUNS")
        .map(|runs| runs.parse().expect("SIM_PROPERTY_RUNS is a u64"))
        .unwrap_or(DEFAULT_RUNS);
    (0..runs).collect()
}

#[test]
fn generated_runs_keep_payments_converge_and_follow_the_policy() {
    let mut failures = Vec::new();
    for seed in seeds() {
        let outcome = generate(seed).and_then(|run| check(&run));
        if let Err(reason) = outcome {
            failures.push((seed, reason));
        }
    }
    if !failures.is_empty() {
        let seeds: Vec<u64> = failures.iter().map(|(seed, _)| *seed).collect();
        for (seed, reason) in &failures {
            eprintln!("seed {seed}: {reason}");
        }
        panic!(
            "{} generated runs failed. Failing seeds: {seeds:?}. Replay one with SIM_PROPERTY_SEED=<seed>.",
            failures.len()
        );
    }
}

/// The properties above hold trivially for runs that never exercise the hard
/// cases. This checks that the generator reaches them.
#[test]
fn generated_runs_reach_the_cases_the_properties_are_about() {
    let (mut reordered, mut duplicated, mut flagged, mut unflagged) = (false, false, false, false);
    let (mut reserved, mut handed_over, mut multi_payment) = (false, false, false);
    for seed in 0..DEFAULT_RUNS {
        let run = generate(seed).unwrap_or_else(|reason| panic!("seed {seed}: {reason}"));
        for step in &run.sim.trace().steps {
            if let Step::Delivered(delivery) = step {
                reordered |= delivery.reordered;
                duplicated |= delivery.duplicate;
            }
        }
        let views = orders(run.recorded.iter()).expect("recorded events are consistent");
        let risk = at_risk(&views, &run.stock);
        flagged |= !risk.is_empty();
        unflagged |= views.keys().any(|order| !risk.contains(order));
        reserved |= views.values().any(|view| view.reserved);
        handed_over |= views.values().any(|view| view.handed_over);
        multi_payment |= run
            .recorded
            .iter()
            .filter(|event| event.kind() == EventKind::Paid)
            .count()
            >= 4;
    }
    assert!(reordered, "no run reordered delivery");
    assert!(duplicated, "no run duplicated delivery");
    assert!(flagged, "no run had an order beyond stock");
    assert!(unflagged, "no run had an order within stock");
    assert!(reserved, "no run recorded a reservation");
    assert!(handed_over, "no run recorded a hand-over");
    assert!(multi_payment, "no run recorded several payments");
}

#[test]
fn the_last_unit_sold_twice_is_flagged_on_both_orders_only_after_sync() {
    let item = ItemId::new(7);
    let stock = BTreeMap::from([(item, 1_u32)]);
    let (left, right) = (DeviceId::new(1), DeviceId::new(2));
    let price = Money::from_minor_units(5_000);

    let mut sim = Simulator::new(11, 2).expect("two devices");
    sim.partition();
    sim.sell(left, item, quantity(1), price).expect("left sale");
    sim.sell(right, item, quantity(1), price)
        .expect("right sale");

    for device in [left, right] {
        let views =
            orders(sim.device(device).expect("device").replica().events()).expect("consistent");
        assert_eq!(
            views.len(),
            1,
            "a partitioned device sees only its own order"
        );
        assert!(
            at_risk(&views, &stock).is_empty(),
            "one order for one unit is within stock"
        );
    }

    sim.reconnect();
    sim.sync().expect("sync");

    for device in [left, right] {
        let views =
            orders(sim.device(device).expect("device").replica().events()).expect("consistent");
        assert_eq!(views.len(), 2);
        assert_eq!(
            at_risk(&views, &stock),
            views.keys().copied().collect(),
            "both competing orders are flagged, neither is first"
        );
        for view in views.values() {
            assert_eq!(view.paid_minor_units, 5_000, "each payment survives once");
            assert!(!view.reserved, "no reservation was recorded");
            assert!(!view.handed_over, "no hand-over was recorded");
        }
    }
}

#[test]
fn a_handed_over_order_is_no_longer_competing_for_stock() {
    let item = ItemId::new(7);
    let stock = BTreeMap::from([(item, 1_u32)]);
    let (left, right) = (DeviceId::new(1), DeviceId::new(2));
    let price = Money::from_minor_units(5_000);

    let mut sim = Simulator::new(12, 2).expect("two devices");
    let (order, _) = sim.sell(left, item, quantity(1), price).expect("left sale");
    sim.sell(right, item, quantity(1), price)
        .expect("right sale");
    sim.record(
        left,
        Fact::HandedOver {
            order: order.order().unwrap(),
            quantity: quantity(1),
        },
    )
    .expect("hand-over");

    let views = orders(sim.device(right).expect("device").replica().events()).expect("consistent");
    assert!(
        at_risk(&views, &stock).is_empty(),
        "one pending order for the one unit left is within stock"
    );
}
