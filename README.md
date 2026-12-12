# daftar-sync

An offline-first ledger for a merchant who sells from more than one device. Each device records orders and payments locally and syncs later. When two devices sell the last unit while disconnected, no recorded payment is lost or duplicated, and the merchant sees what happened.

Status: design. No code beyond the workspace layout exists.

## The problem

A balanced journal does not tell a merchant what to do when two customers each paid for one bag. The system keeps four facts separate: an order was placed, money changed hands, stock was reserved, goods were handed over. Two payments for one bag can both be genuine; the fulfillment decision belongs to the merchant.

## Layout

| Path | Purpose |
| --- | --- |
| `crates/ledger-core` | immutable events and the four facts |
| `crates/outbox` | mutation and outbox event in one local transaction |
| `crates/sync-engine` | send and receive events, tolerate duplicates and reordering |
| `crates/sim` | deterministic multi-device simulator |
| `contract/` | inventory contract consumed by other services (not yet created) |

## Build

```
cargo test --workspace
```
