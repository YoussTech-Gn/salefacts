# Decisions

## DS-1 Inventory policy: provisional orders

Status: default chosen while the owner was unavailable. The owner confirms it by merging this file. Until then it is a proposal, and the other candidates in `docs/DESIGN.md` remain open.

This answers the first question in `docs/DESIGN.md` ("must a sale ever be final while offline?") with no. It does not extend to any other open decision.

### Rules

1. Any device records an order and any payment immediately, online or offline.
2. The ledger never refuses an event because of stock. Stock is not a precondition for recording a fact that already happened.
3. No reservation is ever promised to a customer. A reserved fact exists only when a `Reserved` event was recorded.
4. Fulfillment stays pending until a `HandedOver` event is recorded.
5. After sync, when the pending orders for an item together ask for more than its stock, every one of those competing orders is flagged at risk for staff. No order is treated as first: with one unit and two orders, both are flagged. Staff then decide, for each flagged order, one of: hand over, backorder, or refund.
6. The flag is a view derived from recorded events. It is not a ledger event, and the ledger is not adjusted automatically (see "Decisions already taken" in `docs/DESIGN.md`).
7. Customer-facing text says the request was received and awaits confirmation. It never says "reserved" or "confirmed".

### Consequences

- Two devices can each sell the last unit while disconnected. Both orders and both payments are kept exactly once. Neither is rejected, merged or silently dropped.
- Payment, reservation and fulfillment are reported separately for every order. A paid order can be unreserved and unfulfilled.
- Overselling is possible. The system makes it visible after sync instead of preventing it.
- Refunds are events of their own, not negative payments (`crates/ledger-core/src/units.rs`).
- Availability shown to a customer or another service is a hint taken from the local view. It is not a promise.
- Staff carry the decision for every at-risk order. The system does not rank orders or pick a winner.
- Tests for DS-6 and the contract in DS-8 check outcomes against these rules. No order may appear reserved or handed over unless an event says so.

### If the owner prefers preallocated selling rights

Candidate 2 in `docs/DESIGN.md`. Each device or channel holds a limited number of units it may confirm before disconnecting. What would change:

- Rule 2 changes. A device may refuse to confirm a sale once its allotment is used, so the ledger would need a way to represent allotments and refusals.
- Rule 3 changes. Within its allotment a device can promise a reservation, so a `Reserved` event could be recorded offline.
- Rule 7 changes. Text could say "confirmed" for sales inside the allotment.
- Rule 5 shrinks. Orders beyond an allotment are refused up front instead of flagged after sync. Flagging is still needed for events recorded while an allotment was being changed.
- New work: how allotments are granted, returned and expire, and what happens to unused stock held by a device that never reconnects.
- DS-6 properties and the DS-8 contract would be rewritten around allotments.
- Existing ledger events, the outbox and the sync engine are not expected to change, because they already record facts without judging stock. This has not been checked against an implementation.
