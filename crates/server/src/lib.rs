//! Merchant status view. Each order shows payment, reservation, and fulfillment
//! as separate facts read from the ledger.

mod error;
mod ledger;
mod status;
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
pub use ledger::load_orders;
pub use status::{Fulfillment, OrderStatus, Payment, Reservation, orders_from_events};

pub fn router(database: PathBuf) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/orders/{device}/{sequence}", get(one_order))
        .route("/status.css", get(stylesheet))
        .with_state(Arc::new(database))
}

pub async fn serve(database: PathBuf, listen: SocketAddr) -> Result<(), Error> {
    load_orders(&database)?;
    let router = router(database);
    let listener = tokio::net::TcpListener::bind(listen)
        .await
        .map_err(Error::Bind)?;
    let bound = listener.local_addr().map_err(Error::Bind)?;
    println!("listening on http://{bound}");
    axum::serve(listener, router).await.map_err(Error::Bind)?;
    Ok(())
}

pub fn run() -> Result<(), Error> {
    let (database, listen) = parse_args()?;
    let runtime = tokio::runtime::Runtime::new().map_err(Error::Bind)?;
    runtime.block_on(serve(database, listen))
}

fn parse_args() -> Result<(PathBuf, SocketAddr), Error> {
    let mut args = std::env::args().skip(1);
    let Some(database) = args.next() else {
        return Err(Error::Usage);
    };
    if database == "--help" || database == "-h" {
        return Err(Error::Usage);
    }
    let listen = match args.next() {
        None => SocketAddr::from(([127, 0, 0, 1], 8080)),
        Some(value) => value.parse().map_err(|_| Error::Usage)?,
    };
    if args.next().is_some() {
        return Err(Error::Usage);
    }
    Ok((PathBuf::from(database), listen))
}

async fn index(State(database): State<Arc<PathBuf>>) -> Response {
    match load_orders(database.as_path()) {
        Ok(orders) => Html(view::render_index(&orders)).into_response(),
        Err(error) => server_error(&error),
    }
}

async fn one_order(
    State(database): State<Arc<PathBuf>>,
    Path((device, sequence)): Path<(u64, u64)>,
) -> Response {
    match load_orders(database.as_path()) {
        Ok(orders) => {
            let wanted = OrderId::opened_by(EventId::new(DeviceId::new(device), sequence));
            match orders.into_iter().find(|order| order.order == wanted) {
                Some(order) => Html(view::render_order(&order)).into_response(),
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
