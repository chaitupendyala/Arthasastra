//! Display helpers for templates.

use chrono::{DateTime, NaiveDate, Utc};
use chrono_tz::Tz;

/// "Thu, Nov 12" (adds the year when it is not `today`'s year).
pub fn day_label(date: &str, today: NaiveDate) -> String {
    match date.parse::<NaiveDate>() {
        Ok(d) if d == today => "Today".into(),
        Ok(d) if Some(d) == today.pred_opt() => "Yesterday".into(),
        Ok(d) if d.format("%Y").to_string() == today.format("%Y").to_string() => d.format("%a, %b %-d").to_string(),
        Ok(d) => d.format("%a, %b %-d, %Y").to_string(),
        Err(_) => date.to_string(),
    }
}

/// "Nov 12" / "Nov 12, 2025".
pub fn short_date(d: NaiveDate, today: NaiveDate) -> String {
    if d.format("%Y").to_string() == today.format("%Y").to_string() {
        d.format("%b %-d").to_string()
    } else {
        d.format("%b %-d, %Y").to_string()
    }
}

pub fn short_date_str(date: &str, today: NaiveDate) -> String {
    date.parse::<NaiveDate>().map(|d| short_date(d, today)).unwrap_or_else(|_| date.to_string())
}

/// "in 3 days", "tomorrow", "today".
pub fn days_until(d: NaiveDate, today: NaiveDate) -> String {
    match (d - today).num_days() {
        0 => "today".into(),
        1 => "tomorrow".into(),
        n if n > 1 => format!("in {n} days"),
        _ => "overdue".into(),
    }
}

/// "5 min ago", "3 h ago", or a local date-time for older stamps.
pub fn ago(rfc3339: &str, now: DateTime<Utc>, tz: Tz) -> String {
    let Ok(t) = DateTime::parse_from_rfc3339(rfc3339) else { return "never".into() };
    let t = t.with_timezone(&Utc);
    let mins = (now - t).num_minutes();
    match mins {
        m if m < 1 => "just now".into(),
        m if m < 60 => format!("{m} min ago"),
        m if m < 24 * 60 => format!("{} h ago", m / 60),
        _ => t.with_timezone(&tz).format("%b %-d, %-I:%M %p").to_string(),
    }
}

pub fn local_time(rfc3339: &str, tz: Tz) -> String {
    DateTime::parse_from_rfc3339(rfc3339)
        .map(|t| t.with_timezone(&tz).format("%a, %b %-d · %-I:%M %p").to_string())
        .unwrap_or_else(|_| rfc3339.to_string())
}

/// Percent of `max` for bar widths, at least 2 so tiny bars stay visible.
pub fn pct(value: i64, max: i64) -> u32 {
    if max <= 0 || value <= 0 {
        return 0;
    }
    (((value as f64 / max as f64) * 100.0).round() as u32).clamp(2, 100)
}

pub fn type_label(account_type: &str, subtype: Option<&str>) -> String {
    let base = match account_type {
        "depository" => "Cash",
        "credit" => "Credit card",
        "loan" => "Loan",
        "investment" => "Investment",
        "property" => "Property",
        _ => "Other",
    };
    match subtype {
        Some(s) if !s.is_empty() && account_type != "credit" => {
            let mut c = s.chars();
            let cap = c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default();
            format!("{base} · {cap}")
        }
        _ => base.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        let today: NaiveDate = "2026-11-12".parse().unwrap();
        assert_eq!(day_label("2026-11-12", today), "Today");
        assert_eq!(day_label("2026-11-11", today), "Yesterday");
        assert_eq!(day_label("2026-11-03", today), "Tue, Nov 3");
        assert_eq!(day_label("2025-12-31", today), "Wed, Dec 31, 2025");
        assert_eq!(days_until("2026-11-15".parse().unwrap(), today), "in 3 days");
        assert_eq!(pct(1, 1000), 2);
        assert_eq!(pct(500, 1000), 50);
        assert_eq!(pct(0, 0), 0);
        assert_eq!(type_label("depository", Some("checking")), "Cash · Checking");
        assert_eq!(type_label("credit", Some("credit card")), "Credit card");
    }
}
