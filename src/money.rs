//! Money is integer cents everywhere; this module converts at the edges.

/// Plaid sends decimal dollars as JSON numbers.
pub fn dollars_to_cents(d: f64) -> i64 {
    (d * 100.0).round() as i64
}

/// `$1,234.56`, `-$12.00`.
pub fn fmt(cents: i64) -> String {
    let neg = cents < 0;
    let abs = cents.unsigned_abs();
    let dollars = abs / 100;
    let rem = abs % 100;
    let digits = dollars.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    format!("{}${grouped}.{rem:02}", if neg { "-" } else { "" })
}

/// Rounded to whole dollars for compact headers: `$12,346`.
pub fn fmt_whole(cents: i64) -> String {
    let rounded = (cents as f64 / 100.0).round() as i64 * 100;
    let s = fmt(rounded);
    s.trim_end_matches(".00").to_string()
}

/// Parse user input like `1,234.5`, `$20`, `-15.25` into cents.
pub fn parse(input: &str) -> Option<i64> {
    let s: String = input.trim().chars().filter(|c| *c != ',' && *c != '$' && !c.is_whitespace()).collect();
    if s.is_empty() {
        return None;
    }
    let (neg, s) = match s.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, s.as_str()),
    };
    let (whole, frac) = match s.split_once('.') {
        Some((w, f)) => (w, f),
        None => (s, ""),
    };
    if frac.len() > 2 || !whole.chars().all(|c| c.is_ascii_digit()) || !frac.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if whole.is_empty() && frac.is_empty() {
        return None;
    }
    let w: i64 = if whole.is_empty() { 0 } else { whole.parse().ok()? };
    let f: i64 = if frac.is_empty() { 0 } else { format!("{frac:0<2}").parse().ok()? };
    let v = w.checked_mul(100)?.checked_add(f)?;
    Some(if neg { -v } else { v })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_and_formats() {
        assert_eq!(dollars_to_cents(12.34), 1234);
        assert_eq!(dollars_to_cents(0.1 + 0.2), 30);
        assert_eq!(dollars_to_cents(-4.335), -434);
        assert_eq!(fmt(0), "$0.00");
        assert_eq!(fmt(5), "$0.05");
        assert_eq!(fmt(123456789), "$1,234,567.89");
        assert_eq!(fmt(-100000), "-$1,000.00");
        assert_eq!(fmt_whole(1234567), "$12,346");
        assert_eq!(fmt_whole(-99), "-$1");
    }

    #[test]
    fn parses_input() {
        assert_eq!(parse("1,234.5"), Some(123450));
        assert_eq!(parse("$20"), Some(2000));
        assert_eq!(parse("-15.25"), Some(-1525));
        assert_eq!(parse(".5"), Some(50));
        assert_eq!(parse("1.234"), None);
        assert_eq!(parse("abc"), None);
        assert_eq!(parse(""), None);
        assert_eq!(parse("."), None);
    }
}
