//! Prices as whole smallest units of a currency, never floating point.

/// Digits after the decimal point of `currency` (ISO 4217); 2 unless the code says otherwise.
#[must_use]
pub fn places(currency: &str) -> u32 {
    match currency {
        "BIF" | "CLP" | "DJF" | "GNF" | "ISK" | "JPY" | "KMF" | "KRW" | "PYG" | "RWF" | "UGX"
        | "UYI" | "VND" | "VUV" | "XAF" | "XOF" | "XPF" => 0,
        "BHD" | "IQD" | "JOD" | "KWD" | "LYD" | "OMR" | "TND" => 3,
        _ => 2,
    }
}

/// A currency code: exactly three capital letters.
#[must_use]
pub fn valid_currency(code: &str) -> bool {
    code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase())
}

/// `text` ("12.50", "12.5", "12") in smallest units of a currency with `places` digits; `None`
/// for anything negative, unclear or more precise than the currency. Digits beyond the
/// currency's places are accepted when they are all zero ("1200.00" for yen).
#[must_use]
pub fn parse(text: &str, places: u32) -> Option<u64> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    if whole.is_empty()
        || whole.len() > 12
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
        || (text.contains('.') && fraction.is_empty())
    {
        return None;
    }
    let places = places as usize;
    // Only ASCII digits are left, so byte positions are character positions.
    let (kept, beyond) = fraction.split_at(fraction.len().min(places));
    if !beyond.bytes().all(|b| b == b'0') {
        return None;
    }
    let part = format!("{kept:0<places$}");
    let fraction: u64 = if part.is_empty() {
        0
    } else {
        part.parse().ok()?
    };
    whole
        .parse::<u64>()
        .ok()?
        .checked_mul(10u64.checked_pow(u32::try_from(places).ok()?)?)?
        .checked_add(fraction)
}

/// `units` written with `places` digits after the point.
#[must_use]
pub fn format(units: u64, places: u32) -> String {
    if places == 0 {
        return units.to_string();
    }
    let scale = 10u64.pow(places);
    format!(
        "{}.{:0width$}",
        units / scale,
        units % scale,
        width = places as usize
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prices_are_read_exactly_or_not_at_all() {
        assert_eq!(parse("12.50", 2), Some(1250));
        assert_eq!(parse("12.5", 2), Some(1250));
        assert_eq!(parse("12", 2), Some(1200));
        assert_eq!(parse("1200", 0), Some(1200));
        assert_eq!(parse("1.005", 3), Some(1005));
        assert_eq!(parse("1200.00", 0), Some(1200));
        assert_eq!(parse("12.500", 2), Some(1250));
        for bad in [
            "-1",
            "1.005",
            "",
            ".5",
            "1.",
            "1e3",
            "1,00",
            " 1",
            "9999999999999",
        ] {
            assert_eq!(parse(bad, 2), None, "{bad}");
        }
        assert_eq!(parse("12.5", 0), None);
        assert_eq!(format(1250, 2), "12.50");
        assert_eq!(format(5, 3), "0.005");
        assert_eq!(format(1200, 0), "1200");
        assert_eq!((places("JPY"), places("KWD"), places("EUR")), (0, 3, 2));
        assert!(valid_currency("EUR") && !valid_currency("eur") && !valid_currency("EURO"));
    }
}
