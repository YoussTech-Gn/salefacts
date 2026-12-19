# daftar-sync

An offline-first ledger for a merchant who sells from more than one device. Each device records orders and payments locally. When two devices sell the last unit while disconnected, both payments stay recorded, and the merchant sees payment, reservation and fulfillment as separate facts.

## What exists

| Path | Purpose |
| --- | --- |
| `crates/ledger-core` | immutable events: stock received, ordered, paid, reserved, handed over |
| `crates/outbox` | one SQLite transaction writes the ledger row and the outbox row together |
| `crates/sync-engine` | an in-memory replica that keeps one copy of each event and ignores arrival order |
| `crates/sim` | a seeded simulator of devices, disconnect, reordering and duplicate delivery |
| `crates/server` | HTML status pages and the JSON inventory API in `contract/openapi.yaml` |
| `crates/demo` | the two-device demonstration in `docs/demo.md` |
| `contract/openapi.yaml` | availability, create order, and order status |
| `docs/decisions.md` | the provisional-orders default and the stock rules |
| `web/status.css` | stylesheet for the HTML status pages |

The JSON API reads availability, records an order under an `Operation-Key`, and returns payment, reservation, fulfillment and the at-risk flag. The HTML pages at `/` and `/orders/{device}/{sequence}` show payment, reservation and fulfillment, and mark an order at risk beside those three facts. The index page also counts the orders at risk.

## How to run it

The workspace `Cargo.toml` declares `rust-version = "1.85"`. See Verification for the toolchain that ran the commands below.

```
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Two-device demonstration. The optional argument is the simulator seed. The default seed is 7. The same seed prints the same run.

```
cargo run -p demo
cargo run -p demo -- 7
```

A seed that is not a whole number exits 1 and prints `Error: "usage: demo [seed] [--keep-ledger PATH], where seed is a whole number"`:

```
cargo run -p demo -- not-a-number
```

The server needs an existing ledger file. To see the merchant's pages in a browser, keep the demonstration's ledger and serve it. `--keep-ledger` refuses a path that already exists.

```
cargo run -p demo -- 7 --keep-ledger /tmp/daftar-sync-demo.db
cargo run -p server -- /tmp/daftar-sync-demo.db
```

Then open `http://127.0.0.1:8080/`. It lists the two orders for the one unit, each paid, not reserved and pending. This repository has no command that creates an empty ledger for a merchant.

```
cargo run -p server -- --help
cargo run -p server -- /tmp/daftar-sync-missing-ledger.db
cargo run -p server -- /tmp/daftar-sync-readme-ledger.db
```

`--help` prints the usage text and exits 1. The listen address defaults to `127.0.0.1:8080`. A missing file prints `no ledger file at` and the path, and exits 1.

With the server listening on an empty ledger that already has the outbox tables:

```
curl -sS http://127.0.0.1:8080/
curl -sS http://127.0.0.1:8080/status.css
curl -sS http://127.0.0.1:8080/items/7/availability
curl -sS -X POST http://127.0.0.1:8080/orders -H 'Content-Type: application/json' -H 'Operation-Key: readme-check-1' -d '{"item":7,"quantity":1}'
curl -sS http://127.0.0.1:8080/orders/1/0
```

On that empty ledger, `/` answered `No orders recorded.`, availability answered `Unknown item`, the order was refused with `unknown_item`, and `/orders/1/0` answered that no order was recorded.

## Open limits

- Inventory policy. `docs/decisions.md` records provisional orders as a default chosen while the owner was unavailable. The owner may overrule it. `docs/DESIGN.md` still lists the three candidates as an open owner decision.
- No network sync. `crates/sync-engine` is an in-memory replica. Nothing in this repository sends events from one device to another over a network.
- No command creates an empty merchant ledger. `cargo run -p demo -- --keep-ledger PATH` writes the demonstration's ledger only. The server refuses to start when the database file is missing.
- The HTTP API records an order. It has no endpoint that records a payment, a reservation, a hand-over, or stock received. Those facts appear in status only when the ledger already holds the matching event.
- No refund event exists. `crates/ledger-core` has no refund fact.
- Staff actions for an at-risk order (hand over, backorder, refund) are not implemented. The flag is a view.
- This repository does not generate customer-facing message text.
- HTML labels live in `crates/server/src/view.rs`, not in a separate translation file.
- The two-device demonstration uses the in-memory simulator. It does not use a network, a device clock, or a real second machine.

## Verification

Verified by running, on 19 December 2026, from this repository, with `rustc 1.100.1` and `cargo 1.100.1`:

- `cargo fmt --all --check` exited 0.
- `cargo clippy --workspace --all-targets -- -D warnings` exited 0.
- `cargo test --workspace` exited 0.
- `cargo run -p demo` and `cargo run -p demo -- 7` both exited 0 and printed the same seed-7 run: after reconnect, both orders were at risk, both payments were recorded, reservation was `not_reserved`, fulfillment was `pending`, and availability reported `isPromise: false`.
- `cargo run -p demo -- not-a-number` exited 1 and printed `Error: "usage: demo [seed] [--keep-ledger PATH], where seed is a whole number"`.
- `cargo run -p demo -- 7 --keep-ledger /tmp/daftar-sync-demo.db` exited 0 and printed the same seed-7 run, then the `Serve it with` line. Running it again with the same path exited 1 with `already exists` and left the file unchanged. `cargo run -p server` on that file served `/` with two orders, and `/orders/2-0` answered `atRisk: true`, payment `paid`, reservation `not_reserved`.
- `cargo run -p server -- --help` exited 1 and printed the usage text.
- `cargo run -p server -- /tmp/daftar-sync-missing-ledger.db` exited 1 with `no ledger file at /tmp/daftar-sync-missing-ledger.db`.
- `cargo run -p server -- /tmp/daftar-sync-readme-ledger.db` printed `listening on http://127.0.0.1:8080`. The five `curl` commands above were then run against that process. The same ledger was also served on `127.0.0.1:18080` with an explicit listen address. The ledger file was created for this check with the table definitions in `crates/outbox`; that creation step is not a repository command.

Read in the repository: the crate list, the API routes, the HTML labels, `docs/decisions.md`, `docs/DESIGN.md`, `docs/demo.md`, and `contract/openapi.yaml`.

Assumed: nothing outside this repository. No live model call and no messaging-provider call was made.

## License

Copyright 2026 YoussTech-Gn.

Licensed under the Apache License, Version 2.0 ([LICENSE](LICENSE) or <https://www.apache.org/licenses/LICENSE-2.0>).

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this work, as defined in the Apache-2.0 license, shall be licensed as above, without any additional terms or conditions.
