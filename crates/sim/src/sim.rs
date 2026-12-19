use ledger_core::{DeviceId, Event, EventId, Fact, ItemId, Money, OrderId, Quantity};
use sync_engine::Replica;

use crate::Error;
use crate::rng::Rng;

/// One step recorded in a run, in the order it happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Partitioned,
    Reconnected,
    Recorded { device: DeviceId, event: Event },
    Delivered(Delivery),
}

/// One hand-off of an event to a device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delivery {
    pub to: DeviceId,
    pub event: Event,
    /// True when this device had already been handed the same event in this sync.
    pub duplicate: bool,
    /// True when this delivery was moved ahead of an earlier queued event.
    pub reordered: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Trace {
    pub steps: Vec<Step>,
}

pub struct Device {
    id: DeviceId,
    next_sequence: u64,
    replica: Replica,
}

impl Device {
    fn new(id: DeviceId) -> Self {
        Self {
            id,
            next_sequence: 0,
            replica: Replica::new(),
        }
    }

    pub fn id(&self) -> DeviceId {
        self.id
    }

    pub fn replica(&self) -> &Replica {
        &self.replica
    }

    fn mint(&mut self) -> EventId {
        let id = EventId::new(self.id, self.next_sequence);
        self.next_sequence += 1;
        id
    }
}

/// In-memory devices and the messages waiting between them.
pub struct Simulator {
    seed: u64,
    rng: Rng,
    devices: Vec<Device>,
    partitioned: bool,
    /// Events recorded while partitioned, held until reconnect.
    held: Vec<(DeviceId, Event)>,
    trace: Trace,
}

impl Simulator {
    pub fn new(seed: u64, device_count: u64) -> Result<Self, Error> {
        if device_count == 0 {
            return Err(Error::NoDevices);
        }
        let devices = (0..device_count)
            .map(|id| Device::new(DeviceId::new(id + 1)))
            .collect();
        Ok(Self {
            seed,
            rng: Rng::new(seed),
            devices,
            partitioned: false,
            held: Vec::new(),
            trace: Trace::default(),
        })
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    pub fn trace(&self) -> &Trace {
        &self.trace
    }

    pub fn device(&self, id: DeviceId) -> Option<&Device> {
        self.devices.iter().find(|device| device.id == id)
    }

    pub fn devices(&self) -> &[Device] {
        &self.devices
    }

    pub fn partition(&mut self) {
        self.partitioned = true;
        self.trace.steps.push(Step::Partitioned);
    }

    /// Ends the partition. Held events stay queued until [`Simulator::sync`].
    pub fn reconnect(&mut self) {
        self.partitioned = false;
        self.trace.steps.push(Step::Reconnected);
    }

    /// Records an order and its payment on `device`. The ledger accepts the
    /// events even when the device cannot see the other device's stock.
    pub fn sell(
        &mut self,
        device: DeviceId,
        item: ItemId,
        quantity: Quantity,
        amount: Money,
    ) -> Result<(Event, Event), Error> {
        let order = self.record(device, Fact::Ordered { item, quantity })?;
        let payment = self.record(
            device,
            Fact::Paid {
                order: OrderId::opened_by(order.id()),
                amount,
            },
        )?;
        Ok((order, payment))
    }

    pub fn record(&mut self, device: DeviceId, fact: Fact) -> Result<Event, Error> {
        let slot = self
            .devices
            .iter_mut()
            .find(|candidate| candidate.id == device)
            .ok_or(Error::UnknownDevice(device))?;
        let event = Event::new(slot.mint(), fact).map_err(Error::InvalidEvent)?;
        slot.replica
            .apply(event)
            .map_err(|_| Error::Conflict(event.id()))?;
        self.trace.steps.push(Step::Recorded { device, event });

        if self.partitioned {
            self.held.push((device, event));
        } else {
            self.deliver_now(device, event)?;
        }
        Ok(event)
    }

    /// Delivers every held event. The seed chooses the order, and every event is
    /// also delivered a second time.
    pub fn sync(&mut self) -> Result<(), Error> {
        if self.partitioned {
            return Err(Error::StillPartitioned);
        }
        let mut queued = std::mem::take(&mut self.held);
        let original: Vec<EventId> = queued.iter().map(|(_, event)| event.id()).collect();
        self.reorder(&mut queued);
        // A shuffle can land on the original order. Swap once so this sync
        // still reorders whenever there are at least two held events.
        let unchanged = queued
            .iter()
            .map(|(_, event)| event.id())
            .eq(original.iter().copied());
        if unchanged && queued.len() >= 2 {
            queued.swap(0, 1);
        }
        let reordered = queued
            .iter()
            .map(|(_, event)| event.id())
            .ne(original.iter().copied());

        let mut delivered_once = Vec::new();
        for (from, event) in queued {
            self.deliver_to_others(from, event, false, reordered)?;
            delivered_once.push((from, event));
        }
        // Duplicate every event after the reordered pass, so a receiver sees
        // each event at least twice.
        for (from, event) in delivered_once {
            self.deliver_to_others(from, event, true, reordered)?;
        }
        Ok(())
    }

    fn deliver_now(&mut self, from: DeviceId, event: Event) -> Result<(), Error> {
        self.deliver_to_others(from, event, false, false)
    }

    fn deliver_to_others(
        &mut self,
        from: DeviceId,
        event: Event,
        duplicate: bool,
        reordered: bool,
    ) -> Result<(), Error> {
        for device in &mut self.devices {
            if device.id == from {
                continue;
            }
            device
                .replica
                .apply(event)
                .map_err(|_| Error::Conflict(event.id()))?;
            self.trace.steps.push(Step::Delivered(Delivery {
                to: device.id,
                event,
                duplicate,
                reordered,
            }));
        }
        Ok(())
    }

    fn reorder(&mut self, queued: &mut [(DeviceId, Event)]) {
        if queued.len() < 2 {
            return;
        }
        // Fisher-Yates, driven only by the seed.
        for i in (1..queued.len()).rev() {
            let j = self.rng.index(i + 1);
            queued.swap(i, j);
        }
    }
}
