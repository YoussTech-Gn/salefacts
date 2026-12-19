//! Merchant status view and the JSON inventory API. Each order shows payment,
//! reservation, and fulfillment as separate facts read from the ledger.

mod api;
mod error;
mod ledger;
mod status;
mod stock;
mod view;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use ledger_core::{DeviceId, EventId, OrderId};

pub use error::Error;
pub use ledger::{Snapshot, load_orders, load_snapshot};
pub use status::{Fulfillment, OrderStatus, Payment, Reservation, orders_from_events};
pub use stock::Stock;

/// The device whose events the server records unless told otherwise.
pub const DEFAULT_DEVICE: DeviceId = DeviceId::new(0);

pub fn router(database: PathBuf) -> Router {
    router_for_device(database, DEFAULT_DEVICE)
}

/// `device` names the events the API records, so it must be unique among the
/// devices that sync with this ledger.
pub fn router_for_device(database: PathBuf, device: DeviceId) -> Router {
    api::router(database.clone(), device).merge(status_router(database))
}

fn status_router(database: PathBuf) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/orders/{device}/{sequence}", get(one_order))
        .route("/status.css", get(stylesheet))
        .with_state(Arc::new(database))
}

pub async fn serve(database: PathBuf, listen: SocketAddr) -> Result<(), Error> {
    serve_for_device(database, listen, DEFAULT_DEVICE).await
}

pub async fn serve_for_device(
    database: PathBuf,
    listen: SocketAddr,
    device: DeviceId,
) -> Result<(), Error> {
    load_orders(&database)?;
    let router = router_for_device(database, device);
    let listener = tokio::net::TcpListener::bind(listen)
        .await
        .map_err(Error::Bind)?;
    let bound = listener.local_addr().map_err(Error::Bind)?;
    println!("listening on http://{bound}");
    axum::serve(listener, router).await.map_err(Error::Bind)?;
    Ok(())
}

pub fn run() -> Result<(), Error> {
    let (database, listen, device) = parse_args()?;
    let runtime = tokio::runtime::Runtime::new().map_err(Error::Bind)?;
    runtime.block_on(serve_for_device(database, listen, device))
}

fn parse_args() -> Result<(PathBuf, SocketAddr, DeviceId), Error> {
    let mut positional = Vec::new();
    let mut device = DEFAULT_DEVICE;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => return Err(Error::Usage),
            "--device" => {
                let value = args.next().ok_or(Error::Usage)?;
                device = DeviceId::new(value.parse().map_err(|_| Error::Usage)?);
            }
            _ => positional.push(arg),
        }
    }
    let mut positional = positional.into_iter();
    let database = positional.next().ok_or(Error::Usage)?;
    let listen = match positional.next() {
        None => SocketAddr::from(([127, 0, 0, 1], 8080)),
        Some(value) => value.parse().map_err(|_| Error::Usage)?,
    };
    if positional.next().is_some() {
        return Err(Error::Usage);
    }
    Ok((PathBuf::from(database), listen, device))
}

async fn index(State(database): State<Arc<PathBuf>>) -> Response {
    match load_snapshot(database.as_path()) {
        Ok(Snapshot { orders, stock }) => {
            let at_risk = stock.at_risk(&orders);
            Html(view::render_index(&orders, &at_risk)).into_response()
        }
        Err(error) => server_error(&error),
    }
}

async fn one_order(
    State(database): State<Arc<PathBuf>>,
    Path((device, sequence)): Path<(u64, u64)>,
) -> Response {
    match load_snapshot(database.as_path()) {
        Ok(Snapshot { orders, stock }) => {
            let wanted = OrderId::opened_by(EventId::new(DeviceId::new(device), sequence));
            let at_risk = stock.at_risk(&orders).contains(&wanted);
            match orders.into_iter().find(|order| order.order == wanted) {
                Some(order) => Html(view::render_order(&order, at_risk)).into_response(),
                None => (
                    StatusCode::NOT_FOUND,
                    Html(view::render_missing(device, sequence)),
                )
                    .into_response(),
            }
        }
        Err(error) => server_error(&error),
    }
}

async fn stylesheet() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        view::stylesheet(),
    )
}

fn server_error(error: &Error) -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Html(view::render_error(error)),
    )
        .into_response()
}
