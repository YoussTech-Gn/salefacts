use ledger_core::{DeviceId, EventKind, ItemId, Money, Quantity};

use crate::Error;
use crate::sim::{Simulator, Step};

/// Result of the one-unit, two-device scenario.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScenarioResult {
    pub seed: u64,
    pub trace: crate::Trace,
    /// Event ids held by each device after reconnect, in id order.
    pub replicas: Vec<(DeviceId, Vec<ledger_core::EventId>)>,
    pub payments: usize,
}

/// Two devices, one unit. They disconnect, each records a sale of that unit,
/// then reconnect. Delivery is reordered and every event is duplicated.
pub fn one_unit_two_devices(seed: u64) -> Result<ScenarioResult, Error> {
    let mut sim = Simulator::new(seed, 2)?;
    let left = DeviceId::new(1);
    let right = DeviceId::new(2);
    let item = ItemId::new(7);
    let unit = Quantity::new(1).expect("one unit is a valid quantity");
    let price = Money::from_minor_units(5_000);

    sim.partition();
    sim.sell(left, item, unit, price)?;
    sim.sell(right, item, unit, price)?;

    let left_sees_right = sim
        .device(left)
        .expect("device 1")
        .replica()
        .events()
        .any(|event| event.id().device() == right);
    let right_sees_left = sim
        .device(right)
        .expect("device 2")
        .replica()
        .events()
        .any(|event| event.id().device() == left);
    if left_sees_right || right_sees_left {
        return Err(Error::PartitionLeaked);
    }

    sim.reconnect();
    sim.sync()?;

    let mut replicas = Vec::new();
    let mut payments = 0;
    for device in sim.devices() {
        let ids: Vec<_> = device.replica().events().map(|event| event.id()).collect();
        if device.id() == left {
            payments = device
                .replica()
                .events()
                .filter(|event| event.kind() == EventKind::Paid)
                .count();
        }
        replicas.push((device.id(), ids));
    }

    let saw_reorder = sim
        .trace()
        .steps
        .iter()
        .any(|step| matches!(step, Step::Delivered(delivery) if delivery.reordered));
    let saw_duplicate = sim
        .trace()
        .steps
        .iter()
        .any(|step| matches!(step, Step::Delivered(delivery) if delivery.duplicate));
    if !saw_reorder || !saw_duplicate {
        return Err(Error::ScenarioFaultMissing);
    }

    Ok(ScenarioResult {
        seed,
        trace: sim.trace().clone(),
        replicas,
        payments,
    })
}
