use ledger_core::{DeviceId, EventKind};
use sim::{Step, one_unit_two_devices};

#[test]
fn the_same_seed_reproduces_the_one_unit_two_device_run() {
    let first = one_unit_two_devices(7).expect("scenario");
    let second = one_unit_two_devices(7).expect("scenario");
    assert_eq!(first, second);
}

#[test]
fn the_scenario_partitions_reorders_and_duplicates() {
    let result = one_unit_two_devices(7).expect("scenario");

    assert!(
        result
            .trace
            .steps
            .iter()
            .any(|step| matches!(step, Step::Partitioned)),
        "scenario must partition the devices"
    );
    assert!(
        result
            .trace
            .steps
            .iter()
            .any(|step| matches!(step, Step::Reconnected)),
        "scenario must reconnect the devices"
    );
    assert!(
        result
            .trace
            .steps
            .iter()
            .any(|step| { matches!(step, Step::Delivered(delivery) if delivery.reordered) }),
        "scenario must reorder delivery"
    );
    assert!(
        result
            .trace
            .steps
            .iter()
            .any(|step| { matches!(step, Step::Delivered(delivery) if delivery.duplicate) }),
        "scenario must duplicate delivery"
    );
}

#[test]
fn both_payments_survive_once_and_the_replicas_agree() {
    let result = one_unit_two_devices(7).expect("scenario");
    assert_eq!(result.payments, 2, "each device recorded one payment");
    assert_eq!(result.replicas.len(), 2);
    assert_eq!(result.replicas[0].1, result.replicas[1].1);

    let payments = result
        .trace
        .steps
        .iter()
        .filter(|step| {
            matches!(
                step,
                Step::Recorded { event, .. } if event.kind() == EventKind::Paid
            )
        })
        .count();
    assert_eq!(payments, 2);

    for (device, ids) in &result.replicas {
        assert_eq!(
            ids.len(),
            4,
            "device {} should hold both sales",
            device.get()
        );
    }
    assert_eq!(result.replicas[0].0, DeviceId::new(1));
    assert_eq!(result.replicas[1].0, DeviceId::new(2));
}

#[test]
fn a_different_seed_can_change_delivery_without_losing_events() {
    let first = one_unit_two_devices(1).expect("scenario");
    let second = one_unit_two_devices(2).expect("scenario");
    assert_eq!(first.replicas, second.replicas);
    assert_eq!(first.payments, second.payments);
}
