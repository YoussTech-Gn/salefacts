# Two-device demonstration

One unit of stock, two devices, and a sale on each while disconnected. The demonstration follows the provisional-orders policy in `docs/decisions.md`: both sales are recorded, nothing is promised, and both orders are flagged for the merchant.

## Run it

```
cargo run -p demo
```

The optional argument is the simulator seed (default 7). The same seed prints the same run, and `cargo test -p demo` checks that every seed tried ends in the same outcome. The output below is the unedited output of that command on this commit.

To look at step 4 in a browser, add `--keep-ledger PATH`: the run is the same, device 1's ledger stays at PATH, and `cargo run -p server -- PATH` serves it at `http://127.0.0.1:8080/`. An existing PATH is refused.

```
seed 7: two devices, one unit of item 7

1. Connected. Device 1 records one unit received.
   event 1-0: 1 unit(s) of item 7 received
   device 1 sees 1 event(s), 0 order(s), 1 on hand, at risk: []
   device 2 sees 1 event(s), 0 order(s), 1 on hand, at risk: []

2. Disconnected. Each device sells the unit.
   event 1-1: ordered 1 of item 7
   event 1-2: paid 5000 for order 1-1
   event 2-0: ordered 1 of item 7
   event 2-1: paid 5000 for order 2-0
   device 1 sees 3 event(s), 1 order(s), 1 on hand, at risk: []
   device 2 sees 3 event(s), 1 order(s), 1 on hand, at risk: []

3. Reconnected. Held events are delivered out of order and twice.
   8 deliveries, 8 reordered, 4 repeats
   device 1 sees 5 event(s), 2 order(s), 1 on hand, at risk: [1-1, 2-0]
   device 2 sees 5 event(s), 2 order(s), 1 on hand, at risk: [1-1, 2-0]

4. The merchant's view: device 1's ledger served by the server.
   GET /items/7/availability -> 200 OK
{
  "isPromise": false,
  "item": 7,
  "onHand": 1
}
   GET /orders/1-1 -> 200 OK
{
  "atRisk": true,
  "fulfillment": {
    "state": "pending"
  },
  "item": 7,
  "order": "1-1",
  "payment": {
    "amount": 5000,
    "state": "paid"
  },
  "quantity": 1,
  "reservation": {
    "state": "not_reserved"
  }
}
   GET /orders/2-0 -> 200 OK
{
  "atRisk": true,
  "fulfillment": {
    "state": "pending"
  },
  "item": 7,
  "order": "2-0",
  "payment": {
    "amount": 5000,
    "state": "paid"
  },
  "quantity": 1,
  "reservation": {
    "state": "not_reserved"
  }
}
```

## What the run shows

1. Device 1 records the unit as received, and both devices see one unit on hand. This is a ledger event, so stock is a fact and not a setting.
2. While disconnected, each device sells that unit and takes payment. Each device sees one order and nothing at risk, because on its own view one order asks for one unit. Neither device refused the sale.
3. After reconnecting, events arrive out of order and every event arrives twice. Both devices end with the same five events, both orders, and the same flags: both orders are at risk, neither is first.
4. The merchant's view is the server answering from device 1's ledger. Both payments are recorded once each (5000). Reservation is `not_reserved` and fulfillment is `pending` for both orders, because no `Reserved` or `HandedOver` event exists. Availability says `onHand: 1` and `isPromise: false`: reading it does not reserve the unit.

What the merchant does next (hand over, backorder or refund, per order) is a staff decision and is not part of this run.

## Limits

- The devices are the in-memory simulator in `crates/sim`. No network, disk or clock is involved between them.
- The merchant's view in step 4 is the JSON API of `contract/openapi.yaml`. The HTML status page at `/` shows payment, reservation and fulfillment but not the at-risk flag, which is a separate task.
- No live model call and no WhatsApp call is made.
