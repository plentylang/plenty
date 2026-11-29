//! Decode a decimal source literal into the two base-10^19 words used by
//! std.decimal. The coefficient and explicit scale never pass through a float.
use super::*;

#[derive(Clone, Copy, Default)]
pub(super) struct DecimalLiteral {
    high: u64,
    low: u64,
    scale: u8,
    negative: bool,
}

impl DecimalLiteral {
    pub(super) fn parse(text: &str, at: &Token) -> Result<Self> {
        let invalid = || at.error("invalid decimal literal");
        let range = || {
            at.error("decimal literal out of range: the coefficient supports up to 38 digits and the scale must be in 0..38")
        };
        let bytes = text.as_bytes();
        if bytes.iter().enumerate().any(|(i, &b)| {
            b == b'_'
                && !(i > 0
                    && bytes[i - 1].is_ascii_digit()
                    && bytes.get(i + 1).is_some_and(u8::is_ascii_digit))
        }) {
            return Err(
                at.error("invalid decimal separator: use a single underscore between digits")
            );
        }
        let (mantissa, exponent) = text.split_once(['e', 'E']).unwrap_or((text, "0"));
        let (negative_exponent, digits) = if let Some(digits) = exponent.strip_prefix('-') {
            (true, digits)
        } else {
            (false, exponent.strip_prefix('+').unwrap_or(exponent))
        };
        if digits.is_empty() {
            return Err(invalid());
        }
        let mut exponent = 0usize;
        for digit in digits.bytes().filter(|&b| b != b'_') {
            if !digit.is_ascii_digit() {
                return Err(invalid());
            }
            exponent = exponent
                .saturating_mul(10)
                .saturating_add(usize::from(digit - b'0'));
        }
        let mut coefficient = 0u128;
        let mut fractional = false;
        let mut places = 0usize;
        let mut has_digit = false;
        for b in mantissa.bytes().filter(|&b| b != b'_') {
            if b == b'.' && !fractional {
                fractional = true;
                continue;
            }
            if !b.is_ascii_digit() {
                return Err(invalid());
            }
            has_digit = true;
            places += usize::from(fractional);
            if coefficient >= 10u128.pow(37) {
                return Err(range());
            }
            coefficient = coefficient * 10 + u128::from(b - b'0');
        }
        if !has_digit {
            return Err(invalid());
        }
        let scale = if negative_exponent {
            places.saturating_add(exponent)
        } else if exponent <= places {
            places - exponent
        } else {
            if coefficient != 0 {
                let extra = exponent - places;
                if extra > 38 || coefficient >= 10u128.pow(38 - extra as u32) {
                    return Err(range());
                }
                coefficient *= 10u128.pow(extra as u32);
            }
            0
        };
        if scale > 38 {
            return Err(range());
        }
        const RADIX: u128 = 10u128.pow(19);
        Ok(Self {
            high: (coefficient / RADIX) as u64,
            low: (coefficient % RADIX) as u64,
            scale: scale as u8,
            negative: false,
        })
    }

    pub(super) fn negated(mut self) -> Self {
        if self.high != 0 || self.low != 0 {
            self.negative = !self.negative;
        }
        self
    }

    pub(super) fn arguments(self, at: &Token) -> Vec<Expr> {
        [
            Expression::Number(format!("{}u64", self.high)),
            Expression::Number(format!("{}u64", self.low)),
            Expression::Number(format!("{}i64", self.scale)),
            Expression::Bool(self.negative),
        ]
        .into_iter()
        .map(|kind| Expr {
            at: at.clone(),
            kind,
        })
        .collect()
    }
}
