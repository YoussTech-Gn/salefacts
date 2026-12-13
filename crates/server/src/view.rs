//! English labels from the ledger facts: payment, reservation, fulfillment,
//! paid, reserved, pending, handed over. Absence of a fact stays absence.

use ledger_core::Money;

use crate::status::{Fulfillment, OrderStatus, Payment, Reservation};

const STYLE: &str = include_str!("../../../web/status.css");

pub fn stylesheet() -> &'static str {
    STYLE
}

pub fn render_index(orders: &[OrderStatus]) -> String {
    let body = if orders.is_empty() {
        "<main><p>No orders recorded.</p></main>".to_owned()
    } else {
        let articles: String = orders.iter().map(render_article).collect();
        format!("<main>\n{articles}</main>")
    };
    document("Order status", &format!("<h1>Order status</h1>\n{body}"))
}

pub fn render_order(order: &OrderStatus) -> String {
    let title = order_reference(order);
    let back = "<p><a href=\"/\">Order status</a></p>";
    document(
        &title,
        &format!(
            "<h1>{title}</h1>\n{back}\n<main>\n{}{}</main>",
            render_line(order),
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

fn render_article(order: &OrderStatus) -> String {
    let (device, sequence) = reference_parts(order);
    let href = format!("/orders/{device}/{sequence}");
    let title = order_reference(order);
    format!(
        "<article>\n<h2><a href=\"{href}\">{title}</a></h2>\n{}\n{}</article>\n",
        render_line(order),
        render_facts(order),
    )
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
        let html = render_order(&sample(
            Payment::Paid(Money::from_minor_units(5_000)),
            Reservation::NotReserved,
            Fulfillment::Pending,
        ));
        assert!(html.contains("<h3>Payment</h3><p>paid, 5000 minor units</p>"));
        assert!(html.contains("<h3>Reservation</h3><p>not reserved</p>"));
        assert!(html.contains("<h3>Fulfillment</h3><p>pending</p>"));
        assert!(!html.to_ascii_lowercase().contains("failed"));
    }

    #[test]
    fn an_error_is_escaped() {
        let html = render_error(&Error::Corrupt("a <tag> & \"quote\""));
        assert!(html.contains("a &lt;tag&gt; &amp; &quot;quote&quot;"));
        assert!(!html.contains("<tag>"));
    }
}
