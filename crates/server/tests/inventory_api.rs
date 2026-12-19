//! The JSON API against `contract/openapi.yaml`.
//!
//! Every response a test receives is checked against the contract file before the
//! test looks at its content: the status must be documented for the operation,
//! the content type must be one the response documents, and the body must satisfy
//! the documented schema. A final test fails if a documented response was never
//! produced, so the contract cannot grow an untested response.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use ledger_core::{DeviceId, Event, EventId, Fact, ItemId, Money, Quantity};
use outbox::Outbox;
use serde_json::{Value, json};
use server::{router, router_for_device};
use tower::ServiceExt;

const SERVER_DEVICE: u64 = 0;

struct Contract(Value);

impl Contract {
    fn load() -> Self {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contract/openapi.yaml");
        let text = std::fs::read_to_string(&path).expect("the contract file is readable");
        Contract(serde_yaml_ng::from_str(&text).expect("the contract is valid YAML"))
    }

    fn resolve<'a>(&'a self, node: &'a Value) -> &'a Value {
        match node.get("$ref").and_then(Value::as_str) {
            Some(reference) => {
                let pointer = reference.strip_prefix('#').expect("local reference");
                self.0.pointer(pointer).expect("reference target exists")
            }
            None => node,
        }
    }

    /// Every `(method, path, status)` the contract documents.
    fn documented(&self) -> BTreeSet<(String, String, String)> {
        let mut found = BTreeSet::new();
        for (path, item) in self.0["paths"].as_object().unwrap() {
            for (method, operation) in item.as_object().unwrap() {
                for status in operation["responses"].as_object().unwrap().keys() {
                    found.insert((method.clone(), path.clone(), status.clone()));
                }
            }
        }
        found
    }

    fn check(
        &self,
        method: &str,
        template: &str,
        status: StatusCode,
        content_type: Option<&str>,
        body: &[u8],
    ) {
        let responses = &self.0["paths"][template][method]["responses"];
        let documented = responses
            .get(status.as_u16().to_string())
            .unwrap_or_else(|| {
                panic!(
                    "{method} {template} answered {status}, which the contract does not document"
                )
            });
        let response = self.resolve(documented);
        let content = response.get("content").and_then(Value::as_object);
        let Some(content) = content else {
            assert!(body.is_empty(), "{method} {template} {status} has no body");
            return;
        };
        let content_type = content_type.expect("a documented body has a content type");
        let media = content
            .get(content_type)
            .unwrap_or_else(|| panic!("{content_type} is not documented for {template} {status}"));
        let value: Value = serde_json::from_slice(body).expect("the body is JSON");
        self.validate(&media["schema"], &value, template);
    }

    fn validate(&self, schema: &Value, instance: &Value, what: &str) {
        let reference = schema["$ref"].as_str().expect("schemas are referenced");
        let rooted = json!({
            "$ref": reference,
            "components": self.0["components"],
        });
        let validator = jsonschema::validator_for(&rooted).expect("the schema compiles");
        let errors: Vec<String> = validator
            .iter_errors(instance)
            .map(|error| error.to_string())
            .collect();
        assert!(
            errors.is_empty(),
            "{what}: {instance} breaks the contract: {errors:?}"
        );
    }
}

struct Reply {
    status: StatusCode,
    body: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).expect("JSON body")
    }
}

struct Api {
    router: Router,
    contract: Contract,
    seen: std::sync::Mutex<BTreeSet<(String, String, String)>>,
}

impl Api {
    fn new(router: Router) -> Self {
        Api {
            router,
            contract: Contract::load(),
            seen: Default::default(),
        }
    }

    async fn call(&self, template: &str, request: Request<Body>) -> Reply {
        let method = request.method().as_str().to_lowercase();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let content_type = response
            .headers()
            .get(header::CONTENT_TYPE)
            .map(|value| value.to_str().unwrap().to_owned());
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        self.contract
            .check(&method, template, status, content_type.as_deref(), &bytes);
        self.seen.lock().unwrap().insert((
            method,
            template.to_owned(),
            status.as_u16().to_string(),
        ));
        Reply {
            status,
            body: String::from_utf8(bytes.to_vec()).unwrap(),
        }
    }

    async fn availability(&self, item: &str) -> Reply {
        let request = Request::builder()
            .uri(format!("/items/{item}/availability"))
            .body(Body::empty())
            .unwrap();
        self.call("/items/{item}/availability", request).await
    }

    async fn order(&self, order: &str) -> Reply {
        let request = Request::builder()
            .uri(format!("/orders/{order}"))
            .body(Body::empty())
            .unwrap();
        self.call("/orders/{order}", request).await
    }

    async fn create(&self, key: Option<&str>, body: &str) -> Reply {
        let mut builder = Request::builder().method("POST").uri("/orders");
        if let Some(key) = key {
            builder = builder.header("Operation-Key", key);
        }
        let request = builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_owned()))
            .unwrap();
        self.call("/orders", request).await
    }
}

fn event_id(device: u64, sequence: u64) -> EventId {
    EventId::new(DeviceId::new(device), sequence)
}

fn qty(units: u32) -> Quantity {
    Quantity::new(units).unwrap()
}

fn received(sequence: u64, item: u64, units: u32) -> Event {
    Event::new(
        event_id(9, sequence),
        Fact::StockReceived {
            item: ItemId::new(item),
            quantity: qty(units),
        },
    )
    .unwrap()
}

fn ordered(device: u64, sequence: u64, item: u64, units: u32) -> Event {
    Event::new(
        event_id(device, sequence),
        Fact::Ordered {
            item: ItemId::new(item),
            quantity: qty(units),
        },
    )
    .unwrap()
}

struct Ledger {
    dir: tempfile::TempDir,
}

impl Ledger {
    fn with(events: &[Event]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut outbox = Outbox::open(&dir.path().join("ledger.db")).unwrap();
        for event in events {
            outbox.record(event).unwrap();
        }
        Ledger { dir }
    }

    fn path(&self) -> PathBuf {
        self.dir.path().join("ledger.db")
    }

    fn api(&self) -> Api {
        Api::new(router(self.path()))
    }

    fn record(&self, event: &Event) {
        Outbox::open(&self.path()).unwrap().record(event).unwrap();
    }

    /// Events in the ledger. None is marked sent in these tests, so the outbox's
    /// pending list is the whole ledger.
    fn event_count(&self) -> usize {
        Outbox::open(&self.path()).unwrap().pending().unwrap().len()
    }
}

#[tokio::test]
async fn availability_is_the_stock_on_hand_and_never_a_promise() {
    let ledger = Ledger::with(&[received(0, 7, 2), received(1, 7, 3)]);
    let api = ledger.api();

    let reply = api.availability("7").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.json(),
        json!({ "item": 7, "onHand": 5, "isPromise": false })
    );
}

#[tokio::test]
async fn an_item_nobody_received_stock_for_is_unknown() {
    // An order alone does not create an item.
    let ledger = Ledger::with(&[received(0, 7, 1), ordered(1, 0, 8, 1)]);
    let api = ledger.api();

    for item in ["8", "99", "-1", "seven", "7.5", "18446744073709551616"] {
        let reply = api.availability(item).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "item {item}");
    }
}

#[tokio::test]
async fn a_known_item_with_nothing_left_is_zero_and_not_unknown() {
    let order = ordered(1, 0, 7, 2);
    let handed = Event::new(
        event_id(1, 1),
        Fact::HandedOver {
            order: order.order().unwrap(),
            quantity: qty(2),
        },
    )
    .unwrap();
    let ledger = Ledger::with(&[received(0, 7, 2), order, handed]);

    let reply = ledger.api().availability("7").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json()["onHand"], 0);
}

#[tokio::test]
async fn an_order_above_stock_is_still_received_and_flagged() {
    let ledger = Ledger::with(&[received(0, 7, 1)]);
    let api = ledger.api();

    let created = api
        .create(Some("key-1"), r#"{"item": 7, "quantity": 5}"#)
        .await;
    assert_eq!(created.status, StatusCode::OK);
    assert_eq!(
        created.json(),
        json!({ "outcome": "received", "order": "0-0" })
    );

    let order = api.order("0-0").await;
    assert_eq!(order.status, StatusCode::OK);
    assert_eq!(
        order.json(),
        json!({
            "order": "0-0",
            "item": 7,
            "quantity": 5,
            "payment": { "state": "not_paid" },
            "reservation": { "state": "not_reserved" },
            "fulfillment": { "state": "pending" },
            "atRisk": true,
        })
    );
    // Reading and ordering take nothing out of stock.
    assert_eq!(api.availability("7").await.json()["onHand"], 1);
}

#[tokio::test]
async fn an_order_within_stock_is_received_and_not_flagged() {
    let ledger = Ledger::with(&[received(0, 7, 2)]);
    let api = ledger.api();
    api.create(Some("a"), r#"{"item":7,"quantity":2}"#).await;

    assert_eq!(api.order("0-0").await.json()["atRisk"], false);
}

#[tokio::test]
async fn two_orders_for_the_last_unit_are_both_flagged_and_neither_first() {
    let ledger = Ledger::with(&[received(0, 7, 1)]);
    let api = ledger.api();
    api.create(Some("a"), r#"{"item":7,"quantity":1}"#).await;
    assert_eq!(api.order("0-0").await.json()["atRisk"], false);

    api.create(Some("b"), r#"{"item":7,"quantity":1}"#).await;

    assert_eq!(api.order("0-0").await.json()["atRisk"], true);
    assert_eq!(api.order("0-1").await.json()["atRisk"], true);
}

#[tokio::test]
async fn more_stock_clears_the_flag_because_the_flag_is_only_a_view() {
    let ledger = Ledger::with(&[received(0, 7, 1)]);
    let api = ledger.api();
    api.create(Some("a"), r#"{"item":7,"quantity":1}"#).await;
    api.create(Some("b"), r#"{"item":7,"quantity":1}"#).await;
    assert_eq!(api.order("0-1").await.json()["atRisk"], true);

    ledger.record(&received(1, 7, 1));

    assert_eq!(api.order("0-0").await.json()["atRisk"], false);
    assert_eq!(api.order("0-1").await.json()["atRisk"], false);
}

#[tokio::test]
async fn payment_reservation_and_fulfillment_are_reported_separately() {
    let order = ordered(1, 0, 7, 2);
    let events = [
        received(0, 7, 5),
        order,
        Event::new(
            event_id(1, 1),
            Fact::Paid {
                order: order.order().unwrap(),
                amount: Money::from_minor_units(2_500),
            },
        )
        .unwrap(),
    ];
    let ledger = Ledger::with(&events);
    let api = ledger.api();

    let paid_only = api.order("1-0").await.json();
    assert_eq!(
        paid_only["payment"],
        json!({ "state": "paid", "amount": 2500 })
    );
    assert_eq!(paid_only["reservation"], json!({ "state": "not_reserved" }));
    assert_eq!(paid_only["fulfillment"], json!({ "state": "pending" }));

    ledger.record(
        &Event::new(
            event_id(1, 2),
            Fact::Reserved {
                order: order.order().unwrap(),
                quantity: qty(1),
            },
        )
        .unwrap(),
    );
    let reserved = api.order("1-0").await.json();
    assert_eq!(
        reserved["reservation"],
        json!({ "state": "reserved", "quantity": 1 })
    );
    assert_eq!(reserved["fulfillment"], json!({ "state": "pending" }));

    ledger.record(
        &Event::new(
            event_id(1, 3),
            Fact::HandedOver {
                order: order.order().unwrap(),
                quantity: qty(2),
            },
        )
        .unwrap(),
    );
    let handed = api.order("1-0").await.json();
    assert_eq!(
        handed["fulfillment"],
        json!({ "state": "handed_over", "quantity": 2 })
    );
    assert_eq!(
        handed["atRisk"], false,
        "a handed-over order is not pending"
    );
}

#[tokio::test]
async fn an_order_is_never_reserved_unless_an_event_says_so() {
    let ledger = Ledger::with(&[received(0, 7, 5)]);
    let api = ledger.api();
    let created = api.create(Some("k"), r#"{"item":7,"quantity":1}"#).await;
    assert_eq!(created.json()["outcome"], "received");

    let order = api.order("0-0").await.json();
    assert_eq!(order["reservation"]["state"], "not_reserved");
    assert_eq!(order["fulfillment"]["state"], "pending");
}

#[tokio::test]
async fn unknown_orders_are_not_found() {
    let ledger = Ledger::with(&[received(0, 7, 1)]);
    let api = ledger.api();

    for order in ["5-5", "nonsense", "0-", "-1", "00-0", "1-2-3", "0-0"] {
        assert_eq!(
            api.order(order).await.status,
            StatusCode::NOT_FOUND,
            "order {order}"
        );
    }
}

#[tokio::test]
async fn a_payment_that_arrived_before_its_order_is_not_an_order_yet() {
    let order = ordered(2, 0, 7, 1);
    let early_payment = Event::new(
        event_id(3, 0),
        Fact::Paid {
            order: order.order().unwrap(),
            amount: Money::from_minor_units(100),
        },
    )
    .unwrap();
    let ledger = Ledger::with(&[received(0, 7, 1), early_payment]);
    let api = ledger.api();
    assert_eq!(api.order("2-0").await.status, StatusCode::NOT_FOUND);

    ledger.record(&order);
    assert_eq!(api.order("2-0").await.status, StatusCode::OK);
}

#[tokio::test]
async fn unknown_item_and_bad_quantity_are_refused_and_record_nothing() {
    let ledger = Ledger::with(&[received(0, 7, 1)]);
    let api = ledger.api();
    let before = ledger.event_count();

    let cases = [
        (r#"{"item":8,"quantity":1}"#, "unknown_item"),
        (r#"{"item":-1,"quantity":1}"#, "unknown_item"),
        (r#"{"item":7,"quantity":0}"#, "invalid_quantity"),
        (r#"{"item":7,"quantity":-3}"#, "invalid_quantity"),
        (r#"{"item":7,"quantity":4294967296}"#, "invalid_quantity"),
        (
            r#"{"item":7,"quantity":9223372036854775808}"#,
            "invalid_quantity",
        ),
    ];
    for (index, (body, reason)) in cases.iter().enumerate() {
        let reply = api.create(Some(&format!("refuse-{index}")), body).await;
        assert_eq!(reply.status, StatusCode::OK, "{body}");
        assert_eq!(
            reply.json(),
            json!({ "outcome": "refused", "reason": reason }),
            "{body}"
        );
    }
    assert_eq!(ledger.event_count(), before);
}

#[tokio::test]
async fn the_largest_quantity_the_ledger_accepts_is_received() {
    let ledger = Ledger::with(&[received(0, 7, 1)]);
    let reply = ledger
        .api()
        .create(Some("big"), r#"{"item":7,"quantity":4294967295}"#)
        .await;
    assert_eq!(reply.json()["outcome"], "received");
}

#[tokio::test]
async fn malformed_requests_are_400_and_store_nothing_under_the_key() {
    let ledger = Ledger::with(&[received(0, 7, 1)]);
    let api = ledger.api();
    let long_key = "k".repeat(129);

    let bad: Vec<(Option<&str>, &str)> = vec![
        (None, r#"{"item":7,"quantity":1}"#),
        (Some(""), r#"{"item":7,"quantity":1}"#),
        (Some(long_key.as_str()), r#"{"item":7,"quantity":1}"#),
        (Some("k"), "not json"),
        (Some("k"), "[]"),
        (Some("k"), "null"),
        (Some("k"), r#"{"item":7}"#),
        (Some("k"), r#"{"quantity":1}"#),
        (Some("k"), r#"{"item":"7","quantity":1}"#),
        (Some("k"), r#"{"item":7,"quantity":"1"}"#),
        (Some("k"), r#"{"item":7,"quantity":1.5}"#),
        (Some("k"), r#"{"item":7.0,"quantity":1}"#),
        (Some("k"), r#"{"item":7,"quantity":1,"note":"x"}"#),
        (Some("k"), r#"{"item":null,"quantity":1}"#),
    ];
    for (key, body) in bad {
        let reply = api.create(key, body).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{key:?} {body}");
    }
    assert_eq!(ledger.event_count(), 1);

    // Key "k" was never stored, so it is still free for a valid request.
    let ok = api.create(Some("k"), r#"{"item":7,"quantity":1}"#).await;
    assert_eq!(ok.json()["outcome"], "received");
}

#[tokio::test]
async fn the_same_key_and_body_returns_the_stored_result_without_a_second_order() {
    let ledger = Ledger::with(&[received(0, 7, 5)]);
    let api = ledger.api();

    let first = api.create(Some("same"), r#"{"item":7,"quantity":1}"#).await;
    let events = ledger.event_count();
    // Same members and values, other whitespace and member order.
    let again = api
        .create(Some("same"), "{ \"quantity\" : 1,\n \"item\" : 7 }")
        .await;

    assert_eq!(first.status, again.status);
    assert_eq!(first.body, again.body);
    assert_eq!(ledger.event_count(), events);
    assert_eq!(api.order("0-1").await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_same_key_with_a_different_body_is_a_conflict_and_changes_nothing() {
    let ledger = Ledger::with(&[received(0, 7, 5)]);
    let api = ledger.api();
    let first = api.create(Some("k"), r#"{"item":7,"quantity":1}"#).await;
    let events = ledger.event_count();

    let conflict = api.create(Some("k"), r#"{"item":7,"quantity":2}"#).await;

    assert_eq!(conflict.status, StatusCode::CONFLICT);
    assert_eq!(ledger.event_count(), events);
    let after = api.create(Some("k"), r#"{"item":7,"quantity":1}"#).await;
    assert_eq!(after.body, first.body, "the stored result is unchanged");
}

#[tokio::test]
async fn a_refused_result_is_stored_under_its_key_too() {
    let ledger = Ledger::with(&[received(0, 7, 1)]);
    let api = ledger.api();
    let refused = api.create(Some("k"), r#"{"item":8,"quantity":1}"#).await;
    assert_eq!(refused.json()["outcome"], "refused");

    ledger.record(&received(1, 8, 1));

    let again = api.create(Some("k"), r#"{"item":8,"quantity":1}"#).await;
    assert_eq!(again.body, refused.body, "the key keeps its first result");
    let fresh = api.create(Some("k2"), r#"{"item":8,"quantity":1}"#).await;
    assert_eq!(fresh.json()["outcome"], "received");
}

#[tokio::test]
async fn the_stored_result_survives_a_restart() {
    let ledger = Ledger::with(&[received(0, 7, 5)]);
    let first = ledger
        .api()
        .create(Some("k"), r#"{"item":7,"quantity":1}"#)
        .await;

    let restarted = ledger.api();
    let again = restarted
        .create(Some("k"), r#"{"item":7,"quantity":1}"#)
        .await;

    assert_eq!(again.body, first.body);
    assert_eq!(ledger.event_count(), 2);
}

#[tokio::test]
async fn repeating_one_key_at_once_records_one_order() {
    let ledger = Ledger::with(&[received(0, 7, 5)]);
    let router = router(ledger.path());
    let mut tasks = Vec::new();
    for _ in 0..8 {
        let router = router.clone();
        tasks.push(tokio::spawn(async move {
            let request = Request::builder()
                .method("POST")
                .uri("/orders")
                .header("Operation-Key", "race")
                .body(Body::from(r#"{"item":7,"quantity":1}"#))
                .unwrap();
            let response = router.oneshot(request).await.unwrap();
            let status = response.status();
            let bytes = response.into_body().collect().await.unwrap().to_bytes();
            (status, String::from_utf8(bytes.to_vec()).unwrap())
        }));
    }
    let mut bodies = BTreeSet::new();
    for task in tasks {
        let (status, body) = task.await.unwrap();
        assert_eq!(status, StatusCode::OK);
        bodies.insert(body);
    }

    assert_eq!(bodies.len(), 1, "every call got the same result");
    assert_eq!(ledger.event_count(), 2, "one stock event and one order");
}

#[tokio::test]
async fn orders_are_recorded_under_the_chosen_device() {
    let ledger = Ledger::with(&[received(0, 7, 5)]);
    let api = Api::new(router_for_device(ledger.path(), DeviceId::new(42)));

    let created = api.create(Some("k"), r#"{"item":7,"quantity":1}"#).await;

    assert_eq!(created.json()["order"], "42-0");
    assert_eq!(api.order("42-0").await.status, StatusCode::OK);
}

#[tokio::test]
async fn the_api_leaves_the_html_status_pages_working() {
    let ledger = Ledger::with(&[received(0, 7, 5)]);
    let api = ledger.api();
    api.create(Some("k"), r#"{"item":7,"quantity":1}"#).await;

    let page = ledger
        .api()
        .router
        .oneshot(
            Request::builder()
                .uri(format!("/orders/{SERVER_DEVICE}/0"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(page.status(), StatusCode::OK);
}

#[test]
fn the_contract_examples_satisfy_their_own_schemas() {
    let contract = Contract::load();
    let schemas = ["Availability", "OrderOutcome", "OrderStatus", "Problem"];
    for name in schemas {
        assert!(contract.0["components"]["schemas"].get(name).is_some());
    }
    let ok = json!({ "item": 7, "onHand": 1, "isPromise": false });
    contract.validate(
        &json!({ "$ref": "#/components/schemas/Availability" }),
        &ok,
        "example",
    );
    // A schema that accepts everything would make the other tests meaningless.
    let bad = json!({ "item": 7, "onHand": 1, "isPromise": true });
    let result = std::panic::catch_unwind(|| {
        Contract::load().validate(
            &json!({ "$ref": "#/components/schemas/Availability" }),
            &bad,
            "negative control",
        );
    });
    assert!(result.is_err(), "the validator rejects a promise");
}

#[tokio::test]
async fn every_documented_response_was_produced_and_checked() {
    let ledger = Ledger::with(&[received(0, 7, 1)]);
    let api = ledger.api();
    api.availability("7").await;
    api.availability("8").await;
    api.create(Some("a"), r#"{"item":7,"quantity":1}"#).await;
    api.create(Some("b"), r#"{"item":8,"quantity":1}"#).await;
    api.create(None, "{}").await;
    api.create(Some("a"), r#"{"item":7,"quantity":2}"#).await;
    api.order("0-0").await;
    api.order("9-9").await;

    let produced = api.seen.lock().unwrap().clone();
    let documented = api.contract.documented();
    assert_eq!(
        documented.difference(&produced).collect::<Vec<_>>(),
        Vec::<&(String, String, String)>::new(),
        "documented responses that no test produced"
    );
    assert_eq!(
        produced.difference(&documented).collect::<Vec<_>>(),
        Vec::<&(String, String, String)>::new(),
        "responses that the contract does not document"
    );
}
