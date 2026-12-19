//! English labels from the ledger facts: payment, reservation, fulfillment,
//! paid, reserved, pending, handed over. Absence of a fact stays absence.
//!
//! The at-risk flag is shown beside the three facts, never in place of one: an
//! at-risk order can still be paid, and the page must not suggest otherwise.

use std::collections::BTreeSet;

use ledger_core::{Money, OrderId};

use crate::status::{Fulfillment, OrderStatus, Payment, Reservation};

const STYLE: &str = include_str!("../../../web/status.css");

pub fn stylesheet() -> &'static str {
    STYLE
}

pub fn render_index(orders: &[OrderStatus], at_risk: &BTreeSet<OrderId>) -> String {
    let body = if orders.is_empty() {
        "<main><p>No orders recorded.</p></main>".to_owned()
    } else {
        let articles: String = orders
            .iter()
            .map(|order| render_article(order, at_risk.contains(&order.order)))
            .collect();
        format!(
            "<main>\n{}{articles}</main>",
            render_risk_summary(at_risk.len())
        )
    };
    document("Order status", &format!("<h1>Order status</h1>\n{body}"))
}

pub fn render_order(order: &OrderStatus, at_risk: bool) -> String {
    let title = order_reference(order);
    let back = "<p><a href=\"/\">Order status</a></p>";
    document(
        &title,
        &format!(
            "<h1>{title}</h1>\n{back}\n<main>\n{}{}{}</main>",
            render_line(order),
            render_risk(at_risk),
            render_facts(order)
        ),
    )
}

pub fn render_missing(device: u64, sequence: u64) -> String {
    document(
        "Order status",
        &format!(
            "<h1>Order status</h1>\n<main><p>No order recorded for device {device}, sequence {sequence}.</p>\n<p><a href=\"/\">Order status</a></p></main>"
        ),
    )
}

pub fn render_error(error: &crate::error::Error) -> String {
    document(
        "Order status",
        &format!(
            "<h1>Order status</h1>\n<main><p>The ledger could not be read.</p>\n<p>{}</p></main>",
            escape(&error.to_string())
        ),
    )
}

fn render_article(order: &OrderStatus, at_risk: bool) -> String {
    let (device, sequence) = reference_parts(order);
    let href = format!("/orders/{device}/{sequence}");
    let title = order_reference(order);
    format!(
        "<article>\n<h2><a href=\"{href}\">{title}</a></h2>\n{}{}\n{}</article>\n",
        render_line(order),
        render_risk(at_risk),
        render_facts(order),
    )
}

/// Rule 5 of `docs/decisions.md`: every competing order is flagged and none is
/// first, so the text names no winner and leaves the choice to staff.
fn render_risk(at_risk: bool) -> &'static str {
    if at_risk {
        "<p class=\"at-risk\"><strong>At risk:</strong> pending orders for this item ask for more than the stock on hand. Staff decide: hand over, backorder or refund.</p>\n"
    } else {
        ""
    }
}

fn render_risk_summary(flagged: usize) -> String {
    match flagged {
        0 => String::new(),
        1 => "<p class=\"at-risk\"><strong>1 order at risk.</strong> It needs a staff decision.</p>\n".to_owned(),
        n => format!(
            "<p class=\"at-risk\"><strong>{n} orders at risk.</strong> Each needs a staff decision.</p>\n"
        ),
    }
}

fn render_facts(order: &OrderStatus) -> String {
    format!(
        "<section><h3>Payment</h3><p>{}</p></section>\n\
         <section><h3>Reservation</h3><p>{}</p></section>\n\
         <section><h3>Fulfillment</h3><p>{}</p></section>\n",
        escape(&payment_text(order.payment)),
        escape(&reservation_text(order.reservation)),
        escape(&fulfillment_text(order.fulfillment)),
    )
}

fn render_line(order: &OrderStatus) -> String {
    let text = match order.line {
        Some(line) => format!("Item {}, {}.", line.item.get(), count(line.quantity.get())),
        None => "No order recorded.".to_owned(),
    };
    format!("<p>{}</p>\n", escape(&text))
}

fn order_reference(order: &OrderStatus) -> String {
    let (device, sequence) = reference_parts(order);
    format!("device {device}, sequence {sequence}")
}

fn reference_parts(order: &OrderStatus) -> (u64, u64) {
    let id = order.order.opening_event();
    (id.device().get(), id.sequence())
}

fn payment_text(payment: Payment) -> String {
    match payment {
        Payment::NotPaid => "not paid".to_owned(),
        Payment::Paid(amount) => format!("paid, {}", money(amount)),
        Payment::Unsummable => "paid, total could not be summed".to_owned(),
    }
}

fn reservation_text(reservation: Reservation) -> String {
    match reservation {
        Reservation::NotReserved => "not reserved".to_owned(),
        Reservation::Reserved(quantity) => format!("reserved, {}", count(quantity.get())),
        Reservation::Unsummable => "reserved, total could not be summed".to_owned(),
    }
}

fn fulfillment_text(fulfillment: Fulfillment) -> String {
    match fulfillment {
        Fulfillment::Pending => "pending".to_owned(),
        Fulfillment::HandedOver(quantity) => format!("handed over, {}", count(quantity.get())),
        Fulfillment::Unsummable => "handed over, total could not be summed".to_owned(),
    }
}

fn count(units: u32) -> String {
    match units {
        1 => "1 unit".to_owned(),
        n => format!("{n} units"),
    }
}

fn money(amount: Money) -> String {
    match amount.minor_units() {
        1 => "1 minor unit".to_owned(),
        n => format!("{n} minor units"),
    }
}

fn document(title: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html>\n\
         <html lang=\"en\">\n\
         <head>\n\
         <meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>{}</title>\n\
         <link rel=\"stylesheet\" href=\"/status.css\">\n\
         </head>\n\
         <body>\n\
         {body}\n\
         </body>\n\
         </html>\n",
        escape(title),
    )
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Error;
    use crate::status::{Fulfillment, OrderLine, OrderStatus, Payment, Reservation};
    use ledger_core::{DeviceId, EventId, ItemId, Money, OrderId, Quantity};

    fn sample(payment: Payment, reservation: Reservation, fulfillment: Fulfillment) -> OrderStatus {
        OrderStatus {
            order: OrderId::opened_by(EventId::new(DeviceId::new(1), 0)),
            line: Some(OrderLine {
                item: ItemId::new(7),
                quantity: Quantity::new(1).unwrap(),
            }),
            payment,
            reservation,
            fulfillment,
        }
    }

    #[test]
    fn the_three_facts_are_labeled_even_when_they_disagree() {
        let html = render_order(
            &sample(
                Payment::Paid(Money::from_minor_units(5_000)),
                Reservation::NotReserved,
                Fulfillment::Pending,
            ),
            false,
        );
        assert!(html.contains("<h3>Payment</h3><p>paid, 5000 minor units</p>"));
        assert!(html.contains("<h3>Reservation</h3><p>not reserved</p>"));
        assert!(html.contains("<h3>Fulfillment</h3><p>pending</p>"));
        assert!(!html.to_ascii_lowercase().contains("failed"));
    }

    #[test]
    fn an_at_risk_order_keeps_its_three_facts_and_names_no_winner() {
        let html = render_order(
            &sample(
                Payment::Paid(Money::from_minor_units(5_000)),
                Reservation::NotReserved,
                Fulfillment::Pending,
            ),
            true,
        );
        assert!(html.contains("<strong>At risk:</strong>"));
        assert!(html.contains("Staff decide: hand over, backorder or refund."));
        assert!(html.contains("<h3>Payment</h3><p>paid, 5000 minor units</p>"));
        assert!(html.contains("<h3>Reservation</h3><p>not reserved</p>"));
        assert!(html.contains("<h3>Fulfillment</h3><p>pending</p>"));
        let lower = html.to_ascii_lowercase();
        for word in ["first", "winner", "cancel", "failed"] {
            assert!(!lower.contains(word), "page says {word:?}");
        }
    }

    #[test]
    fn an_order_that_is_not_at_risk_carries_no_flag() {
        let html = render_order(
            &sample(
                Payment::NotPaid,
                Reservation::NotReserved,
                Fulfillment::Pending,
            ),
            false,
        );
        assert!(!html.contains("at-risk"));
        assert!(!html.contains("At risk"));
    }

    #[test]
    fn an_error_is_escaped() {
        let html = render_error(&Error::Corrupt("a <tag> & \"quote\""));
        assert!(html.contains("a &lt;tag&gt; &amp; &quot;quote&quot;"));
        assert!(!html.contains("<tag>"));
    }
}
