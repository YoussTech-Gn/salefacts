use std::path::Path;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use ledger_core::{DeviceId, Event, EventId, Fact, ItemId, Money, Quantity};
use outbox::Outbox;
use server::router;
use tower::ServiceExt;

fn event_id(device: u64, sequence: u64) -> EventId {
    EventId::new(DeviceId::new(device), sequence)
}

fn qty(units: u32) -> Quantity {
    Quantity::new(units).unwrap()
}

fn ledger(events: &[Event]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let mut outbox = Outbox::open(&dir.path().join("ledger.db")).unwrap();
    for event in events {
        outbox.record(event).unwrap();
    }
    dir
}

async fn body(database: &Path, uri: &str) -> (StatusCode, String) {
    let response = router(database.to_path_buf())
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

#[tokio::test]
async fn the_page_shows_the_three_statuses_independently() {
    let order = Event::new(
        event_id(1, 0),
        Fact::Ordered {
            item: ItemId::new(7),
            quantity: qty(1),
        },
    )
    .unwrap();
    let payment = Event::new(
        event_id(1, 1),
        Fact::Paid {
            order: order.order().unwrap(),
            amount: Money::from_minor_units(5_000),
        },
    )
    .unwrap();
    let dir = ledger(&[order, payment]);
    let path = dir.path().join("ledger.db");

    let (status, html) = body(&path, "/").await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Payment"));
    assert!(html.contains("paid, 5000 minor units"));
    assert!(html.contains("Reservation"));
    assert!(html.contains("not reserved"));
    assert!(html.contains("Fulfillment"));
    assert!(html.contains("pending"));
    assert!(html.contains("href=\"/orders/1/0\""));
    assert!(!html.to_ascii_lowercase().contains("failed"));

    let (status, html) = body(&path, "/orders/1/0").await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Item 7, 1 unit."));
    assert!(html.contains("paid, 5000 minor units"));
    assert!(html.contains("not reserved"));
    assert!(html.contains("pending"));

    let (status, html) = body(&path, "/orders/9/9").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(html.contains("No order recorded for device 9, sequence 9."));
}

#[tokio::test]
async fn an_empty_ledger_has_no_orders_and_the_stylesheet_is_served() {
    let dir = ledger(&[]);
    let path = dir.path().join("ledger.db");
    let (status, html) = body(&path, "/").await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("No orders recorded."));

    let response = router(path)
        .oneshot(
            Request::builder()
                .uri("/status.css")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let content_type = response.headers().get("content-type").unwrap();
    assert_eq!(content_type, "text/css; charset=utf-8");
}

#[tokio::test]
async fn both_orders_for_the_last_unit_are_flagged_on_the_page() {
    let stock = Event::new(
        event_id(1, 0),
        Fact::StockReceived {
            item: ItemId::new(7),
            quantity: qty(1),
        },
    )
    .unwrap();
    let shop = Event::new(
        event_id(1, 1),
        Fact::Ordered {
            item: ItemId::new(7),
            quantity: qty(1),
        },
    )
    .unwrap();
    let counter = Event::new(
        event_id(2, 0),
        Fact::Ordered {
            item: ItemId::new(7),
            quantity: qty(1),
        },
    )
    .unwrap();
    let paid = Event::new(
        event_id(2, 1),
        Fact::Paid {
            order: counter.order().unwrap(),
            amount: Money::from_minor_units(5_000),
        },
    )
    .unwrap();
    let dir = ledger(&[stock, shop, counter, paid]);
    let path = dir.path().join("ledger.db");

    let (status, html) = body(&path, "/").await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("2 orders at risk."));
    assert_eq!(html.matches("<strong>At risk:</strong>").count(), 2);

    for uri in ["/orders/1/1", "/orders/2/0"] {
        let (status, html) = body(&path, uri).await;
        assert_eq!(status, StatusCode::OK);
        assert!(html.contains("<strong>At risk:</strong>"), "{uri}");
    }
    // The flag sits beside the facts: the paid order still reads as paid.
    let (_, html) = body(&path, "/orders/2/0").await;
    assert!(html.contains("paid, 5000 minor units"));
}

#[tokio::test]
async fn an_order_within_stock_is_not_flagged_on_the_page() {
    let stock = Event::new(
        event_id(1, 0),
        Fact::StockReceived {
            item: ItemId::new(7),
            quantity: qty(2),
        },
    )
    .unwrap();
    let order = Event::new(
        event_id(1, 1),
        Fact::Ordered {
            item: ItemId::new(7),
            quantity: qty(1),
        },
    )
    .unwrap();
    let dir = ledger(&[stock, order]);
    let path = dir.path().join("ledger.db");

    let (_, html) = body(&path, "/").await;
    assert!(!html.contains("At risk"));
    assert!(!html.contains("at risk."));
    let (_, html) = body(&path, "/orders/1/1").await;
    assert!(!html.contains("At risk"));
}
