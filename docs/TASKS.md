# Tasks

Each task lists the paths it may touch and how it is accepted.

## DS-1 Inventory policy decision
Paths: `docs/decisions.md`
Accepted when: the owner has chosen between provisional orders, selling rights and online reservation, and the choice is written with its consequences.

## DS-2 Ledger events
Paths: `crates/ledger-core`
Accepted when: money and quantity are distinct types, events are immutable, and ordered/paid/reserved/handed-over are separate event kinds.

## DS-3 Atomic outbox
Paths: `crates/outbox`
Accepted when: a test that kills the process mid-write on real SQLite never leaves an event without its mutation, or a mutation without its event.

## DS-4 Sync engine
Paths: `crates/sync-engine`
Accepted when: applying an event twice equals applying it once, and delivery order does not change the final state.

## DS-5 Simulator
Paths: `crates/sim`
Accepted when: a seed reproduces a run exactly; the one-unit, two-device scenario runs with partition, reordering and duplication.

## DS-6 Property tests
Paths: `crates/sim/tests`
Accepted when: for generated runs, each payment survives exactly once, replicas converge, and outcomes match the policy from DS-1. Failing seeds are printed.

## DS-7 Server and status view
Paths: `crates/server`, `web/`
Accepted when: a merchant can see payment, reservation and fulfillment status independently for any order.

## DS-8 Inventory contract
Paths: `contract/`
Accepted when: `contract/openapi.yaml` is a valid OpenAPI document describing availability, creating an order with an operation key, and order status with payment, reservation and fulfillment shown separately; outcomes follow `docs/decisions.md`.

## DS-10 Order and availability API
Paths: `crates/server`
Accepted when: the server implements `contract/openapi.yaml`, a test reads that file and checks every documented response, and the same operation key returns the stored result without a second order.
Depends on DS-10a for the stock the contract reads.

## DS-10a Stock on hand
Paths: `crates/ledger-core`, `crates/outbox`, `crates/server`, `docs/decisions.md`
Accepted when: stock received is a ledger event, quantity on hand and the at-risk flag are derived from recorded events, and an operation key and the events it caused are stored in one transaction.

## DS-9a Demonstration runner
Paths: `crates/demo`
Accepted when: one command runs two simulated devices, one unit, disconnect, both sales and reconnect, and prints the merchant's view from the server. The same seed prints the same run.

## DS-9 Two-device demonstration
Paths: `docs/demo.md`
Accepted when: a recorded run shows two devices, one unit, disconnect, both sales, reconnect and the merchant's view.
Depends on DS-9a for the command that produces the run.

## DS-11 At-risk flag on the status pages
Paths: `crates/server`, `web/`, `README.md`
Accepted when: the HTML index and order pages show the at-risk flag of `docs/decisions.md` rule 5 beside payment, reservation and fulfillment, name no winner, and a test with two orders for the last unit finds both flagged.

## DOC-1 README reflects what exists
Paths: `README.md`
Accepted when: every command in it was run and works, every claim matches merged code, and open limits are listed.

## DS-12 Keep the demonstration's ledger
Paths: `crates/demo`, `docs/demo.md`, `README.md`
Accepted when: `cargo run -p demo -- --keep-ledger PATH` writes device 1's ledger to PATH and the server can serve it, an existing PATH is refused and left unchanged, and the output without the flag is unchanged.
