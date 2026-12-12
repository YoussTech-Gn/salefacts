# Design

## Goal

Make a disconnected sale safe to record and honest to reconcile, then expose an inventory contract that other services can rely on.

## Decisions already taken

- Keep the atomic outbox and immutable transaction history.
- Model four facts separately: ordered, paid, reserved, handed over.
- Do not adjust the ledger automatically before the merchant knows what happened. An automatic entry could encode the wrong explanation.

## Open decisions (owner)

The inventory policy is the owner's decision. Three candidates:

1. Provisional offline orders. Either device records the order and any payment immediately; fulfillment stays pending until reconciliation. Staff explain a pending order or issue a refund.
2. Preallocated selling rights. Each device or channel holds a limited number of units it may confirm before disconnecting. A device can run out while another still holds unused stock.
3. Online reservation for scarce stock. A final confirmation needs a central reservation. A disconnected seller defers the promise. Works only if every competing channel honors the same policy.

First question to the owner: must a sale ever be final while offline? If yes, design selling rights before any interface work. If no, start with provisional orders.

## Verification approach

Start the simulator with one unit and two disconnected devices. Reverse event delivery, duplicate every event, reconnect. Check that every recorded payment survives exactly once, replicas agree, and both customer-facing outcomes follow the chosen policy. Use real storage in transaction and recovery tests. Publish seeds and failing cases from generated tests.
