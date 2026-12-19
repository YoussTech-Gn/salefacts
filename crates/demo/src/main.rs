//! The two-device demonstration: one unit, two disconnected devices, two sales.
//!
//! Run it with `cargo run -p demo [seed] [--keep-ledger PATH]`. Every line it
//! prints comes from the simulator and from the server's own router, nothing is
//! scripted. The same seed prints the same run. With `--keep-ledger`, device 1's
//! ledger is written to PATH so `cargo run -p server -- PATH` can serve it.

use std::error::Error;
use std::path::PathBuf;

use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt;
use ledger_core::{DeviceId, Event, Fact, ItemId, Money, OrderId, Quantity};
use outbox::Outbox;
use server::{Stock, orders_from_events, router_for_device};
use sim::{Simulator, Step};
use tower::ServiceExt;

const ITEM: ItemId = ItemId::new(7);
const PRICE: u64 = 5_000;
const USAGE: &str = "usage: demo [seed] [--keep-ledger PATH], where seed is a whole number";

struct Args {
    seed: u64,
    keep_ledger: Option<PathBuf>,
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Args, &'static str> {
    let mut seed = None;
    let mut keep_ledger = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if arg == "--keep-ledger" {
            let path = args.next().ok_or(USAGE)?;
            if keep_ledger.replace(PathBuf::from(path)).is_some() {
                return Err(USAGE);
            }
        } else if seed.is_none() {
            seed = Some(arg.parse().map_err(|_| USAGE)?);
        } else {
            return Err(USAGE);
        }
    }
    Ok(Args {
        seed: seed.unwrap_or(7),
        keep_ledger,
    })
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let Args { seed, keep_ledger } = parse_args(std::env::args().skip(1))?;
    // Checked before the run so a typo never costs a merchant's ledger file.
    if let Some(path) = &keep_ledger {
        if path.exists() {
            return Err(format!(
                "{} already exists; the demo does not overwrite it",
                path.display()
            )
            .into());
        }
    }
    let (shop, counter) = (DeviceId::new(1), DeviceId::new(2));
    let unit = Quantity::new(1)?;

    println!("seed {seed}: two devices, one unit of item {}", ITEM.get());
    let mut sim = Simulator::new(seed, 2)?;

    println!("\n1. Connected. Device 1 records one unit received.");
    let stock = sim.record(
        shop,
        Fact::StockReceived {
            item: ITEM,
            quantity: unit,
        },
    )?;
    println!("   {}", describe(&stock));
    show(&sim, shop)?;
    show(&sim, counter)?;

    println!("\n2. Disconnected. Each device sells the unit.");
    sim.partition();
    let (shop_order, shop_payment) = sim.sell(shop, ITEM, unit, Money::from_minor_units(PRICE))?;
    println!("   {}", describe(&shop_order));
    println!("   {}", describe(&shop_payment));
    let (counter_order, counter_payment) =
        sim.sell(counter, ITEM, unit, Money::from_minor_units(PRICE))?;
    println!("   {}", describe(&counter_order));
    println!("   {}", describe(&counter_payment));
    show(&sim, shop)?;
    show(&sim, counter)?;

    println!("\n3. Reconnected. Held events are delivered out of order and twice.");
    sim.reconnect();
    sim.sync()?;
    let (mut reordered, mut duplicates, mut deliveries) = (0, 0, 0);
    let mut after_reconnect = false;
    for step in &sim.trace().steps {
        match step {
            Step::Reconnected => after_reconnect = true,
            Step::Delivered(delivery) if after_reconnect => {
                deliveries += 1;
                reordered += usize::from(delivery.reordered);
                duplicates += usize::from(delivery.duplicate);
            }
            _ => {}
        }
    }
    println!("   {deliveries} deliveries, {reordered} reordered, {duplicates} repeats");
    show(&sim, shop)?;
    show(&sim, counter)?;

    println!("\n4. The merchant's view: device 1's ledger served by the server.");
    let directory = tempfile::tempdir()?;
    let path = keep_ledger
        .clone()
        .unwrap_or_else(|| directory.path().join("ledger.db"));
    let mut ledger = Outbox::open(&path)?;
    let held = sim.device(shop).ok_or("device 1 is missing")?;
    for event in held.replica().events() {
        ledger.record(event)?;
    }
    drop(ledger);
    let app = router_for_device(path, DeviceId::new(99));
    get(&app, &format!("/items/{}/availability", ITEM.get())).await?;
    for order in [shop_order, counter_order] {
        get(&app, &format!("/orders/{}", order_name(order.order()))).await?;
    }
    if let Some(path) = keep_ledger {
        println!(
            "\nLedger kept at {0}. Serve it with: cargo run -p server -- {0}",
            path.display()
        );
    }
    Ok(())
}

fn order_name(order: Option<OrderId>) -> String {
    match order {
        Some(order) => {
            let event = order.opening_event();
            format!("{}-{}", event.device().get(), event.sequence())
        }
        None => String::from("none"),
    }
}

fn describe(event: &Event) -> String {
    let id = event.id();
    let at = format!("event {}-{}", id.device().get(), id.sequence());
    match event.fact() {
        Fact::StockReceived { item, quantity } => {
            format!(
                "{at}: {} unit(s) of item {} received",
                quantity.get(),
                item.get()
            )
        }
        Fact::Ordered { item, quantity } => {
            format!("{at}: ordered {} of item {}", quantity.get(), item.get())
        }
        Fact::Paid { order, amount } => format!(
            "{at}: paid {} for order {}",
            amount.minor_units(),
            order_name(Some(*order))
        ),
        Fact::Reserved { order, quantity } => format!(
            "{at}: reserved {} for order {}",
            quantity.get(),
            order_name(Some(*order))
        ),
        Fact::HandedOver { order, quantity } => format!(
            "{at}: handed over {} for order {}",
            quantity.get(),
            order_name(Some(*order))
        ),
    }
}

/// What one device can tell from the events it holds, with the same derivation
/// the server uses.
fn show(sim: &Simulator, device: DeviceId) -> Result<(), Box<dyn Error>> {
    let held = sim.device(device).ok_or("unknown device")?;
    let events: Vec<Event> = held.replica().events().copied().collect();
    let orders = orders_from_events(events.iter().copied())?;
    let stock = Stock::from_events(events.iter().copied(), &orders)?;
    let at_risk = stock.at_risk(&orders);
    let names: Vec<String> = at_risk
        .iter()
        .map(|order| order_name(Some(*order)))
        .collect();
    println!(
        "   device {} sees {} event(s), {} order(s), {} on hand, at risk: [{}]",
        device.get(),
        events.len(),
        orders.len(),
        stock.on_hand(ITEM),
        names.join(", ")
    );
    Ok(())
}

async fn get(app: &axum::Router, uri: &str) -> Result<(), Box<dyn Error>> {
    let response = app
        .clone()
        .oneshot(Request::builder().uri(uri).body(Body::empty())?)
        .await?;
    let status = response.status();
    let bytes = response.into_body().collect().await?.to_bytes();
    let body: serde_json::Value = serde_json::from_slice(&bytes)?;
    println!(
        "   GET {uri} -> {status}\n{}",
        serde_json::to_string_pretty(&body)?
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Args, &'static str> {
        parse_args(args.iter().map(|arg| (*arg).to_owned()))
    }

    #[test]
    fn seed_and_ledger_path_are_read_in_either_order() {
        let args = parse(&["3", "--keep-ledger", "a.db"]).unwrap();
        assert_eq!(
            (args.seed, args.keep_ledger),
            (3, Some(PathBuf::from("a.db")))
        );
        let args = parse(&["--keep-ledger", "a.db", "3"]).unwrap();
        assert_eq!(
            (args.seed, args.keep_ledger),
            (3, Some(PathBuf::from("a.db")))
        );
    }

    #[test]
    fn no_arguments_keep_the_default_seed_and_no_ledger() {
        let args = parse(&[]).unwrap();
        assert_eq!((args.seed, args.keep_ledger), (7, None));
    }

    #[test]
    fn a_missing_path_or_extra_argument_is_refused() {
        assert!(parse(&["--keep-ledger"]).is_err());
        assert!(parse(&["1", "2"]).is_err());
        assert!(parse(&["--keep-ledger", "a", "--keep-ledger", "b"]).is_err());
    }
}
