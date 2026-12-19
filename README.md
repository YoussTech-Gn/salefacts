# SaleFacts

**A sales ledger for shops that sell from more than one phone, even when the internet is down. No sale or payment is lost, and when two phones sell the same last item, the merchant sees it.**

## Why it exists

Many small shops sell from two or three phones on a weak connection. When two phones each sell the last bag while offline, most apps either block the sale, drop one of the records, or quietly show stock that is not there. The money was taken either way. SaleFacts keeps every fact and shows the conflict to a person who can fix it.

## What it does

- **Designed to record every sale on the phone first.** An order and its payment are saved locally, online or offline, and nothing waits for a network. Today this is shown with simulated devices; there is no phone app yet.
- **Never loses or doubles an event (inside the ledger).** A crash cannot save a sale without also queuing it to send, and events that arrive twice or out of order are counted once. Nothing sends the queue between real devices yet.
- **Keeps three facts apart.** For each order the merchant sees *paid*, *reserved* and *handed over* separately. A paid order is not treated as a delivered one.
- **Flags conflicts instead of hiding them.** When orders ask for more stock than exists, every competing order is marked *at risk*. No order is picked as the winner; staff decide to hand over, backorder or refund.

The full rule set is in [docs/decisions.md](docs/decisions.md).

## Quick start

You need Rust 1.85 or newer.

Watch two phones sell the last unit while offline, then reconnect:

```sh
cargo run -p demo
```

The demo prints each step. After reconnect, both phones agree: two orders, both paid, neither reserved, both at risk. The same seed always prints the same run (`cargo run -p demo -- 7`).

See the merchant's view in a browser:

```sh
cargo run -p demo -- 7 --keep-ledger /tmp/salefacts-demo.db
cargo run -p server -- /tmp/salefacts-demo.db
```

Open <http://127.0.0.1:8080/>. The page says `2 orders at risk. Each needs a staff decision.` and lists both orders with payment, reservation and fulfillment shown apart.

The same server answers a small JSON API, described in [contract/openapi.yaml](contract/openapi.yaml):

```sh
curl http://127.0.0.1:8080/items/7/availability
curl http://127.0.0.1:8080/orders/2-0
curl -X POST http://127.0.0.1:8080/orders \
  -H 'Content-Type: application/json' -H 'Operation-Key: try-1' \
  -d '{"item":7,"quantity":1}'
```

Sending the same `Operation-Key` twice records the order once and returns the same answer.

## Status

Early. The core works and is tested. It is not ready for a real shop.

**Works today**

- Events are stored as a list of facts that never change: stock received, ordered, paid, reserved, handed over.
- A ledger row and its outbox row are written in one SQLite transaction.
- A seeded simulator shows two devices converge after disconnects, reordering and duplicate delivery.
- A web page and JSON API show each order's three facts and the at-risk flag.

**Not yet**

- No network sync. Devices are simulated in memory; nothing sends events between real phones yet.
- The API can create an order, but not record a payment, reservation, hand-over or stock delivery.
- No refund event, and no staff buttons for at-risk orders. The flag is view only.
- No command to create an empty ledger for a new shop. The server only opens the demo's ledger.
- The stock policy in `docs/decisions.md` is a default chosen while the owner was away. The owner may change it.

## How it is tested

CI runs formatting, lint (`clippy -D warnings`) and the full test suite on every change. The tests include:

- crash tests that kill the process in the middle of a write and check nothing is half saved;
- seeded tests that deliver events in random order and twice, and check every device ends with the same ledger;
- API and page tests for the at-risk flag and the `Operation-Key` rule.

Run them locally:

```sh
cargo test --workspace
```

## Project layout

```text
crates/ledger-core   the facts: stock received, ordered, paid, reserved, handed over
crates/outbox        saves a fact and its outgoing copy in one transaction
crates/sync-engine   merges events from other devices, once each, in any order
crates/sim           seeded simulator of devices, disconnects and duplicates
crates/server        status pages and the JSON inventory API
crates/demo          the two-phone demonstration
contract/            OpenAPI description of the inventory API
docs/                decisions, design, demo walkthrough, task list
```

## Related

[UnknownSend](https://github.com/YoussTech-Gn/unknownsend) is a WhatsApp order bot that reads stock through this repository's inventory API.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Open work is listed in [docs/TASKS.md](docs/TASKS.md).

## License

Copyright 2026 YoussTech-Gn.

Licensed under the Apache License, Version 2.0 ([LICENSE](LICENSE) or <https://www.apache.org/licenses/LICENSE-2.0>).

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this work, as defined in the Apache-2.0 license, shall be licensed as above, without any additional terms or conditions.
