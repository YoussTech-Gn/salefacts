//! The JSON API described by `contract/openapi.yaml`.
//!
//! Every handler reads or writes the ledger file on a blocking thread, because
//! the outbox is synchronous SQLite.

use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use ledger_core::{DeviceId, Fact, ItemId, OrderId, Quantity};
use outbox::{Operation, Outbox};
use serde_json::{Map, Number, Value, json};

use crate::error::Error;
use crate::ledger::{Snapshot, load_snapshot};
use crate::status::{Fulfillment, OrderStatus, Payment, Reservation};

struct Config {
    database: PathBuf,
    /// The device whose events this server records. It must differ from every
    /// other device that syncs with this ledger.
    device: DeviceId,
}

pub fn router(database: PathBuf, device: DeviceId) -> Router {
    Router::new()
        .route("/items/{item}/availability", get(availability))
        .route("/orders", post(create_order))
        .route("/orders/{order}", get(order_status))
        .with_state(Arc::new(Config { database, device }))
}

async fn availability(State(config): State<Arc<Config>>, Path(item): Path<String>) -> Response {
    let Ok(item) = item.parse::<u64>().map(ItemId::new) else {
        return unknown_item();
    };
    match blocking(move || load_snapshot(&config.database)).await {
        Ok(Snapshot { stock, .. }) if stock.knows(item) => json_response(&json!({
            "item": item.get(),
            "onHand": stock.on_hand(item),
            "isPromise": false,
        })),
        Ok(_) => unknown_item(),
        Err(error) => server_error(&error.to_string()),
    }
}

async fn order_status(State(config): State<Arc<Config>>, Path(order): Path<String>) -> Response {
    let Some(wanted) = parse_order_id(&order) else {
        return order_not_found();
    };
    let loaded = blocking(move || load_snapshot(&config.database)).await;
    let Snapshot { orders, stock } = match loaded {
        Ok(snapshot) => snapshot,
        Err(error) => return server_error(&error.to_string()),
    };
    // An order whose opening event has not arrived has no item or quantity yet.
    let Some((status, line)) = orders
        .iter()
        .find(|status| status.order == wanted)
        .and_then(|status| status.line.map(|line| (status, line)))
    else {
        return order_not_found();
    };
    let at_risk = stock.at_risk(&orders).contains(&wanted);
    match order_json(status, line.item, line.quantity, at_risk) {
        Some(body) => json_response(&body),
        None => server_error("a recorded total is too large to report"),
    }
}

async fn create_order(
    State(config): State<Arc<Config>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(key) = operation_key(&headers) else {
        return malformed();
    };
    let Some(request) = parse_create_order(&body) else {
        return malformed();
    };
    let done = blocking(move || record(&config, &key, &request)).await;
    match done {
        Ok(Operation::Recorded(body) | Operation::Stored(body)) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json")],
            body,
        )
            .into_response(),
        Ok(Operation::KeyReused) => problem(
            StatusCode::CONFLICT,
            "Operation key reused with a different body",
        ),
        Err(error) => server_error(&error.to_string()),
    }
}

fn record(config: &Config, key: &str, request: &CreateOrder) -> Result<Operation, Error> {
    // Whether the item is known cannot change from known to unknown, because
    // stock events are never removed. A check made before the write therefore
    // cannot let through an order for an item that is not known at that moment.
    let known = load_snapshot(&config.database)?.stock;
    let refusal = match (request.item, request.quantity) {
        (Item::Known(item), _) if !known.knows(item) => Some("unknown_item"),
        (Item::Negative, _) => Some("unknown_item"),
        (_, Qty::Invalid) => Some("invalid_quantity"),
        _ => None,
    };
    let mut outbox = Outbox::open(&config.database)?;
    let device = config.device;
    let operation = outbox.record_operation(key, &request.canonical(), device, |first| {
        match (refusal, request.item, request.quantity) {
            (None, Item::Known(item), Qty::Valid(quantity)) => {
                let order = OrderId::opened_by(ledger_core::EventId::new(device, first));
                (
                    vec![Fact::Ordered { item, quantity }],
                    json!({ "outcome": "received", "order": order_name(order) }).to_string(),
                )
            }
            (reason, ..) => (
                Vec::new(),
                json!({ "outcome": "refused", "reason": reason.unwrap_or("unknown_item") })
                    .to_string(),
            ),
        }
    })?;
    Ok(operation)
}

#[derive(Clone, Copy)]
enum Item {
    Known(ItemId),
    /// A well-formed integer below zero: no such item can exist.
    Negative,
}

#[derive(Clone, Copy)]
enum Qty {
    Valid(Quantity),
    /// A well-formed integer below 1 or above the largest the ledger accepts.
    Invalid,
}

struct CreateOrder {
    item: Item,
    quantity: Qty,
    item_text: String,
    quantity_text: String,
}

impl CreateOrder {
    /// The same for any two bodies with the same members and values.
    fn canonical(&self) -> String {
        format!("item={};quantity={}", self.item_text, self.quantity_text)
    }
}

/// `None` when the body is not a JSON object with exactly an integer `item` and
/// an integer `quantity`.
fn parse_create_order(body: &[u8]) -> Option<CreateOrder> {
    let Value::Object(members) = serde_json::from_slice(body).ok()? else {
        return None;
    };
    if members.len() != 2 {
        return None;
    }
    let item = integer(&members, "item")?;
    let quantity = integer(&members, "quantity")?;
    let item_kind = match u64::try_from(item) {
        Ok(id) => Item::Known(ItemId::new(id)),
        Err(_) => Item::Negative,
    };
    let quantity_kind = match u32::try_from(quantity)
        .ok()
        .and_then(|n| Quantity::new(n).ok())
    {
        Some(quantity) => Qty::Valid(quantity),
        None => Qty::Invalid,
    };
    Some(CreateOrder {
        item: item_kind,
        quantity: quantity_kind,
        item_text: item.to_string(),
        quantity_text: quantity.to_string(),
    })
}

fn integer(members: &Map<String, Value>, name: &str) -> Option<i128> {
    let number: &Number = members.get(name)?.as_number()?;
    number
        .as_i64()
        .map(i128::from)
        .or_else(|| number.as_u64().map(i128::from))
}

fn operation_key(headers: &HeaderMap) -> Option<String> {
    let key = headers.get("operation-key")?.to_str().ok()?;
    (1..=128).contains(&key.len()).then(|| key.to_owned())
}

fn order_name(order: OrderId) -> String {
    let event = order.opening_event();
    format!("{}-{}", event.device().get(), event.sequence())
}

/// Only the exact text produced by [`order_name`] names an order.
fn parse_order_id(text: &str) -> Option<OrderId> {
    let (device, sequence) = text.split_once('-')?;
    let event =
        ledger_core::EventId::new(DeviceId::new(device.parse().ok()?), sequence.parse().ok()?);
    let order = OrderId::opened_by(event);
    (order_name(order) == text).then_some(order)
}

fn order_json(
    status: &OrderStatus,
    item: ItemId,
    quantity: Quantity,
    at_risk: bool,
) -> Option<Value> {
    let payment = match status.payment {
        Payment::NotPaid => json!({ "state": "not_paid" }),
        Payment::Paid(amount) => {
            let amount = i64::try_from(amount.minor_units()).ok()?;
            json!({ "state": "paid", "amount": amount })
        }
        Payment::Unsummable => return None,
    };
    let reservation = match status.reservation {
        Reservation::NotReserved => json!({ "state": "not_reserved" }),
        Reservation::Reserved(units) => json!({ "state": "reserved", "quantity": units.get() }),
        Reservation::Unsummable => return None,
    };
    let fulfillment = match status.fulfillment {
        Fulfillment::Pending => json!({ "state": "pending" }),
        Fulfillment::HandedOver(units) => {
            json!({ "state": "handed_over", "quantity": units.get() })
        }
        Fulfillment::Unsummable => return None,
    };
    Some(json!({
        "order": order_name(status.order),
        "item": item.get(),
        "quantity": quantity.get(),
        "payment": payment,
        "reservation": reservation,
        "fulfillment": fulfillment,
        "atRisk": at_risk,
    }))
}

async fn blocking<T, E>(work: impl FnOnce() -> Result<T, E> + Send + 'static) -> Result<T, BoxError>
where
    T: Send + 'static,
    E: Into<BoxError> + Send + 'static,
{
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result.map_err(Into::into),
        Err(join) => Err(Box::new(join)),
    }
}

type BoxError = Box<dyn std::error::Error + Send + Sync>;

fn json_response(body: &Value) -> Response {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json")],
        body.to_string(),
    )
        .into_response()
}

fn problem(status: StatusCode, title: &str) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/problem+json")],
        json!({ "title": title, "status": status.as_u16() }).to_string(),
    )
        .into_response()
}

fn unknown_item() -> Response {
    problem(StatusCode::NOT_FOUND, "Unknown item")
}

fn order_not_found() -> Response {
    problem(StatusCode::NOT_FOUND, "Order not found")
}

fn malformed() -> Response {
    problem(StatusCode::BAD_REQUEST, "Malformed request")
}

fn server_error(detail: &str) -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        [(header::CONTENT_TYPE, "application/problem+json")],
        json!({
            "title": "Internal error",
            "status": 500,
            "detail": detail,
        })
        .to_string(),
    )
        .into_response()
}
