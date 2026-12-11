//! Recurring-series detection, done locally so it does not depend on which
//! Plaid products the free plan includes. A series is the same merchant,
//! same direction (money in or out), at a regular interval, with a roughly
//! stable amount.

use std::collections::BTreeMap;

use chrono::{Datelike, Duration, Months, NaiveDate};

#[derive(Debug, Clone)]
pub struct Txn {
    pub merchant_key: String,
    pub name: String,
    pub date: NaiveDate,
    /// Plaid sign: positive = money out.
    pub amount_cents: i64,
    pub category_name: String,
    pub category_kind: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frequency {
    Weekly,
    Biweekly,
    TwiceMonthly,
    Monthly,
    Quarterly,
    Yearly,
}

impl Frequency {
    pub fn label(&self) -> &'static str {
        match self {
            Frequency::Weekly => "Weekly",
            Frequency::Biweekly => "Every 2 weeks",
            Frequency::TwiceMonthly => "Twice a month",
            Frequency::Monthly => "Monthly",
            Frequency::Quarterly => "Quarterly",
            Frequency::Yearly => "Yearly",
        }
    }
    pub fn days(&self) -> f64 {
        match self {
            Frequency::Weekly => 7.0,
            Frequency::Biweekly => 14.0,
            Frequency::TwiceMonthly => 15.22,
            Frequency::Monthly => 30.44,
            Frequency::Quarterly => 91.31,
            Frequency::Yearly => 365.25,
        }
    }
    fn next_after(&self, d: NaiveDate) -> NaiveDate {
        match self {
            Frequency::Weekly => d + Duration::days(7),
            Frequency::Biweekly => d + Duration::days(14),
            Frequency::TwiceMonthly => {
                if d.day() < 15 {
                    d.with_day(15).unwrap_or(d + Duration::days(15))
                } else {
                    // last day of the month
                    let first_next = (d.with_day(1).unwrap() + Months::new(1)).with_day(1).unwrap();
                    let last = first_next - Duration::days(1);
                    if d < last { last } else { first_next + Duration::days(14) }
                }
            }
            Frequency::Monthly => d.checked_add_months(Months::new(1)).unwrap_or(d + Duration::days(30)),
            Frequency::Quarterly => d.checked_add_months(Months::new(3)).unwrap_or(d + Duration::days(91)),
            Frequency::Yearly => d.checked_add_months(Months::new(12)).unwrap_or(d + Duration::days(365)),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Series {
    pub merchant_key: String,
    pub name: String,
    pub frequency: Frequency,
    /// Typical size of one occurrence, always positive.
    pub typical_cents: i64,
    pub is_income: bool,
    pub category_name: String,
    pub count: usize,
    pub last_date: NaiveDate,
    pub next_date: NaiveDate,
    /// Normalised to a monthly amount, for the "per month" total.
    pub monthly_cents: i64,
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = v.len();
    if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 }
}

fn classify(intervals: &[i64]) -> Option<Frequency> {
    let mut iv: Vec<f64> = intervals.iter().map(|&d| d as f64).collect();
    let m = median(&mut iv);
    let (freq, lo, hi) = match m {
        m if (5.0..=9.0).contains(&m) => (Frequency::Weekly, 5, 9),
        m if (12.0..=18.0).contains(&m) => {
            if intervals.iter().all(|&d| d == 14) { (Frequency::Biweekly, 13, 15) } else { (Frequency::TwiceMonthly, 12, 18) }
        }
        m if (25.0..=35.0).contains(&m) => (Frequency::Monthly, 25, 35),
        m if (80.0..=100.0).contains(&m) => (Frequency::Quarterly, 80, 100),
        m if (340.0..=390.0).contains(&m) => (Frequency::Yearly, 340, 390),
        _ => return None,
    };
    // Most gaps must agree with the cadence (one skipped or doubled month is tolerated).
    let regular = intervals.iter().filter(|&&d| d >= lo && d <= hi).count();
    if (regular as f64) < (intervals.len() as f64 * 0.7).ceil() {
        return None;
    }
    Some(freq)
}

/// Everyday spending that repeats by habit rather than by bill: a weekly
/// grocery run is not a subscription.
const HABIT_CATEGORIES: &[&str] = &["Groceries", "Restaurants & coffee", "Shopping", "Transportation", "Personal care"];

/// Detect series active as of `today`. Transfers and habit categories are
/// ignored; weekly and fortnightly charges must also be near-constant.
pub fn detect(txns: &[Txn], today: NaiveDate) -> Vec<Series> {
    let mut groups: BTreeMap<(String, bool), Vec<&Txn>> = BTreeMap::new();
    for t in txns.iter().filter(|t| t.category_kind != "transfer" && t.amount_cents != 0 && !HABIT_CATEGORIES.contains(&t.category_name.as_str())) {
        groups.entry((t.merchant_key.clone(), t.amount_cents < 0)).or_default().push(t);
    }

    let mut out = vec![];
    for ((key, is_income), mut list) in groups {
        list.sort_by_key(|t| t.date);
        // Collapse same-day duplicates (e.g. a split charge) into one occurrence.
        let mut occ: Vec<(NaiveDate, i64)> = vec![];
        for t in &list {
            match occ.last_mut() {
                Some((d, amt)) if *d == t.date => *amt += t.amount_cents.abs(),
                _ => occ.push((t.date, t.amount_cents.abs())),
            }
        }
        // Judge on the most recent year of history.
        let recent: Vec<(NaiveDate, i64)> = occ.iter().rev().take(13).rev().cloned().collect();
        if recent.len() < 2 {
            continue;
        }
        let intervals: Vec<i64> = recent.windows(2).map(|w| (w[1].0 - w[0].0).num_days()).collect();
        let Some(freq) = classify(&intervals) else { continue };
        if freq != Frequency::Yearly && recent.len() < 3 {
            continue;
        }

        let mut amounts: Vec<f64> = recent.iter().map(|(_, a)| *a as f64).collect();
        let typical = median(&mut amounts.clone());
        let tolerance = if matches!(freq, Frequency::Weekly | Frequency::Biweekly) && !is_income { 0.05 } else { 0.4 };
        let close = amounts.iter_mut().filter(|a| (**a - typical).abs() <= typical * tolerance).count();
        if (close as f64) < (recent.len() as f64 * 0.6) {
            continue;
        }

        let last_date = recent.last().unwrap().0;
        // Stale series (a cancelled subscription) drop off after ~1.6 cycles.
        if (today - last_date).num_days() as f64 > freq.days() * 1.6 + 3.0 {
            continue;
        }
        let mut next_date = freq.next_after(last_date);
        while next_date < today {
            next_date = freq.next_after(next_date);
        }
        let latest = list.last().unwrap();
        out.push(Series {
            merchant_key: key,
            name: latest.name.clone(),
            frequency: freq,
            typical_cents: typical.round() as i64,
            is_income,
            category_name: latest.category_name.clone(),
            count: occ.len(),
            last_date,
            next_date,
            monthly_cents: (typical * 30.44 / freq.days()).round() as i64,
        });
    }
    out.sort_by_key(|s| (s.next_date, s.name.clone()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    fn t(key: &str, date: &str, cents: i64, cat: &str, kind: &str) -> Txn {
        Txn { merchant_key: key.into(), name: key.to_uppercase(), date: d(date), amount_cents: cents, category_name: cat.into(), category_kind: kind.into() }
    }

    #[test]
    fn finds_monthly_subscription_and_biweekly_salary() {
        let mut txns = vec![];
        for m in 5..=11 {
            txns.push(t("netflix", &format!("2026-{m:02}-03"), 1549, "Entertainment", "expense"));
        }
        let mut day = d("2026-06-05");
        while day <= d("2026-11-06") {
            txns.push(t("acme payroll", &day.to_string(), -312_500, "Paycheck", "income"));
            day += Duration::days(14);
        }
        // noise: irregular coffee, and a weekly grocery habit
        for date in ["2026-10-01", "2026-10-02", "2026-10-19", "2026-11-09"] {
            txns.push(t("blue bottle", date, 650, "Restaurants & coffee", "expense"));
        }
        for w in 0..8 {
            txns.push(t("heb", &(d("2026-09-20") + Duration::days(w * 7)).to_string(), 7000 + w * 100, "Groceries", "expense"));
        }
        // a transfer that looks monthly must be ignored
        for m in 6..=11 {
            txns.push(t("savings xfer", &format!("2026-{m:02}-01"), 50_000, "Transfers", "transfer"));
        }

        let s = detect(&txns, d("2026-11-12"));
        assert_eq!(s.len(), 2, "{s:#?}");
        let netflix = s.iter().find(|x| x.merchant_key == "netflix").unwrap();
        assert_eq!(netflix.frequency, Frequency::Monthly);
        assert_eq!(netflix.typical_cents, 1549);
        assert_eq!(netflix.next_date, d("2026-12-03"));
        assert!(!netflix.is_income);
        let pay = s.iter().find(|x| x.is_income).unwrap();
        assert_eq!(pay.frequency, Frequency::Biweekly);
        assert_eq!(pay.next_date, d("2026-11-20"));
        assert_eq!(pay.monthly_cents, (312_500.0 * 30.44 / 14.0_f64).round() as i64);
    }

    #[test]
    fn drops_cancelled_and_wildly_varying_series() {
        let mut txns = vec![];
        for m in 1..=6 {
            txns.push(t("gym", &format!("2026-{m:02}-10"), 4000, "Personal care", "expense"));
        }
        for (m, amt) in [(7, 1000), (8, 9000), (9, 300), (10, 15000), (11, 2000)] {
            txns.push(t("amazon", &format!("2026-{m:02}-12"), amt, "Shopping", "expense"));
        }
        assert!(detect(&txns, d("2026-11-12")).is_empty());
    }

    #[test]
    fn twice_monthly_pay_and_yearly() {
        let mut txns = vec![];
        for m in 7..=10 {
            txns.push(t("employer", &format!("2026-{m:02}-15"), -200_000, "Paycheck", "income"));
            let last = (d(&format!("2026-{:02}-01", m + 1)) - Duration::days(1)).to_string();
            txns.push(t("employer", &last, -200_000, "Paycheck", "income"));
        }
        txns.push(t("employer", "2026-11-15", -200_000, "Paycheck", "income"));
        txns.push(t("domain", "2024-12-01", 1500, "Services", "expense"));
        txns.push(t("domain", "2025-12-01", 1500, "Services", "expense"));
        let s = detect(&txns, d("2026-11-16"));
        let pay = s.iter().find(|x| x.merchant_key == "employer").unwrap();
        assert_eq!(pay.frequency, Frequency::TwiceMonthly);
        assert_eq!(pay.next_date, d("2026-11-30"));
        let dom = s.iter().find(|x| x.merchant_key == "domain").unwrap();
        assert_eq!(dom.frequency, Frequency::Yearly);
        assert_eq!(dom.next_date, d("2026-12-01"));
    }
}
