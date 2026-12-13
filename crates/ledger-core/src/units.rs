use std::error::Error;
use std::fmt;

/// An amount of money in the smallest unit of the ledger's currency.
///
/// The currency is not part of the type: the ledger records one currency. Amounts
/// are unsigned because refunds are events of their own, not negative payments.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Money(u64);

impl Money {
    pub const fn from_minor_units(minor_units: u64) -> Self {
        Self(minor_units)
    }

    pub const fn minor_units(self) -> u64 {
        self.0
    }

    pub const fn is_zero(self) -> bool {
        self.0 == 0
    }

    /// Returns `None` on overflow. Wrapping would turn a large total into a small one.
    pub const fn checked_add(self, other: Money) -> Option<Money> {
        match self.0.checked_add(other.0) {
            Some(sum) => Some(Money(sum)),
            None => None,
        }
    }
}

/// A count of units of stock. Never zero: an order, reservation or hand-over of
/// nothing is not a fact worth recording.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Quantity(u32);

impl Quantity {
    pub const fn new(units: u32) -> Result<Self, ZeroQuantity> {
        if units == 0 {
            Err(ZeroQuantity)
        } else {
            Ok(Self(units))
        }
    }

    pub const fn get(self) -> u32 {
        self.0
    }

    /// Returns `None` on overflow.
    pub const fn checked_add(self, other: Quantity) -> Option<Quantity> {
        match self.0.checked_add(other.0) {
            Some(sum) => Some(Quantity(sum)),
            None => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZeroQuantity;

impl fmt::Display for ZeroQuantity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a quantity must be at least one unit")
    }
}

impl Error for ZeroQuantity {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_quantity_is_rejected() {
        assert_eq!(Quantity::new(0), Err(ZeroQuantity));
        assert_eq!(Quantity::new(1).map(Quantity::get), Ok(1));
    }

    #[test]
    fn money_addition_reports_overflow_instead_of_wrapping() {
        let max = Money::from_minor_units(u64::MAX);
        let one = Money::from_minor_units(1);
        assert_eq!(max.checked_add(one), None);
        assert_eq!(one.checked_add(one), Some(Money::from_minor_units(2)));
    }

    #[test]
    fn quantity_addition_reports_overflow_instead_of_wrapping() {
        let max = Quantity::new(u32::MAX).unwrap();
        let one = Quantity::new(1).unwrap();
        assert_eq!(max.checked_add(one), None);
        assert_eq!(one.checked_add(one), Quantity::new(2).ok());
    }

    #[test]
    fn the_same_number_is_a_different_value_in_each_type() {
        assert_eq!(Money::from_minor_units(3).minor_units(), 3);
        assert_eq!(Quantity::new(3).unwrap().get(), 3);
    }
}
