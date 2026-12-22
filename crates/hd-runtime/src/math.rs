//! The division and square root unit. Source: GBATEK, "DS Maths".

/// Quotient and remainder. In mode 0 both numbers have 32 bits, in mode 2 both
/// have 64, otherwise only the numerator has.
pub fn divide(mode : u16, numerator : i64, denominator : i64) -> (i64, i64) {
    let numerator = if mode == 0 { numerator as i32 as i64 } else { numerator };
    let denominator = if mode == 2 { denominator } else { denominator as i32 as i64 };
    let (quotient, remainder) = match denominator {
        0 => (if numerator < 0 { 1 } else { -1 }, numerator),
        _ => (numerator.wrapping_div(denominator), numerator.wrapping_rem(denominator)),
    };
    // The 32-bit unit gets the upper half wrong when the result does not fit
    // or there is none; for -MAX/-1 this happens to give the correct result
    if mode == 0 && denominator == 0 {
        return (quotient ^ !0 << 32, remainder);
    }
    (quotient, remainder)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Results round towards zero, and the modes differ in the bits they use.
    #[test]
    fn ordinary_divisions() {
        assert_eq!(divide(0, -7, 2), (-3, -1));
        assert_eq!(divide(0, 5 << 32 | 100, 7 << 32 | 10), (10, 0));
        assert_eq!(divide(1, 1 << 40, 7 << 32 | 2), (1 << 39, 0));
        assert_eq!(divide(2, 1 << 40, 1 << 33), (128, 0));
    }

    /// The cases GBATEK lists under "Division Overflows".
    #[test]
    fn overflows() {
        assert_eq!(divide(0, 9, 0), (0x0000_0000_FFFF_FFFF, 9));
        assert_eq!(divide(0, -9, 0), (0xFFFF_FFFF_0000_0001_u64 as i64, -9));
        assert_eq!(divide(2, 9, 0), (-1, 9));
        assert_eq!(divide(1, -9, 0), (1, -9));
        assert_eq!(divide(0, i32::MIN as i64, -1), (0x8000_0000, 0));
        assert_eq!(divide(2, i64::MIN, -1), (i64::MIN, 0));
    }
}
