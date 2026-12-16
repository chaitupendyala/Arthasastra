//! Reading a photographed or PDF bill into lines.
//!
//! By default everything stays on the Pi: Tesseract reads photos and
//! `pdftotext` reads PDFs, then [`parse_text`] picks out items, tax, tip and
//! totals. With `ARTHA_RECEIPT_PARSER=claude` the bill is sent to Anthropic's
//! API instead, which reads crumpled or handwritten receipts far better but
//! means the image leaves your network.
//!
//! Either way the result is only a starting point: every line can be edited
//! before the split is saved.

use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;
use serde_json::json;

use crate::config::ReceiptConfig;
use crate::split::{Kind, Line};

/// Largest upload accepted (phones send 2–6 MB photos; the web page and the
/// app shrink them first).
pub const MAX_BYTES: usize = 15 * 1024 * 1024;

pub const TYPES: &[&str] = &["image/jpeg", "image/png", "image/webp", "application/pdf"];

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Parsed {
    pub lines: Vec<Line>,
    pub subtotal: Option<i64>,
    pub total: Option<i64>,
    /// The text that was read (Tesseract/pdftotext), or the model's answer.
    pub text: String,
    /// Things worth checking, e.g. "items add up to $1 less than the subtotal".
    pub notes: Vec<String>,
}

impl Parsed {
    pub fn has_tip(&self) -> bool {
        self.lines.iter().any(|l| l.kind == Kind::Tip)
    }
}

/// Read a bill with the configured parser. Returns the parse and the
/// parser's name.
pub async fn read(cfg: &ReceiptConfig, bytes: &[u8], content_type: &str) -> Result<(Parsed, &'static str)> {
    if !TYPES.contains(&content_type) {
        bail!("Upload a JPEG, PNG or WebP photo, or a PDF.");
    }
    match cfg {
        ReceiptConfig::Local => {
            let text = if content_type == "application/pdf" { pdf_text(bytes).await? } else { ocr(bytes).await? };
            if text.trim().is_empty() {
                bail!("Couldn't read any text on that bill. Try a sharper, straighter photo, or type the items in.");
            }
            Ok((parse_text(&text), "tesseract"))
        }
        ReceiptConfig::Claude { api_key, model, base_url } => Ok((read_with_claude(api_key, model, base_url, bytes, content_type).await?, "claude")),
    }
}

// ------------------------------------------------------------------ local

struct TempFile(std::path::PathBuf);

impl TempFile {
    fn write(bytes: &[u8], ext: &str) -> Result<TempFile> {
        let name = format!("artha-receipt-{}.{ext}", hex::encode(rand::random::<[u8; 8]>()));
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, bytes).context("writing the bill to a temporary file")?;
        Ok(TempFile(path))
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

async fn run(cmd: &str, args: &[&std::ffi::OsStr]) -> Result<String> {
    let child = tokio::process::Command::new(cmd)
        .args(args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => anyhow!("{cmd} is not installed on the server (it comes with the Docker image)"),
            _ => anyhow!("starting {cmd}: {e}"),
        })?;
    let out = tokio::time::timeout(Duration::from_secs(120), child.wait_with_output())
        .await
        .map_err(|_| anyhow!("{cmd} took longer than two minutes"))??;
    if !out.status.success() {
        bail!("{cmd} failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

async fn ocr(bytes: &[u8]) -> Result<String> {
    let f = TempFile::write(bytes, "img")?;
    // --psm 4: one column of text of varying sizes, which is what a receipt is.
    run("tesseract", &[f.0.as_os_str(), "stdout".as_ref(), "--psm".as_ref(), "4".as_ref(), "-c".as_ref(), "preserve_interword_spaces=1".as_ref()]).await
}

async fn pdf_text(bytes: &[u8]) -> Result<String> {
    let f = TempFile::write(bytes, "pdf")?;
    let text = run("pdftotext", &["-layout".as_ref(), f.0.as_os_str(), "-".as_ref()]).await?;
    if text.trim().is_empty() {
        bail!("That PDF is a scan with no text in it. Upload a photo of it instead.");
    }
    Ok(text)
}

/// A money amount at the end of a receipt line, e.g. `12.99`, `$1,204.50`,
/// `-3.00`, `(3.00)`, `3.00-`, `12,99`, optionally followed by a short tax
/// flag such as `T` or `F`. Returns (amount in cents, the text before it).
fn trailing_amount(line: &str) -> Option<(i64, &str)> {
    let mut rest = line.trim_end();
    // Drop a lone trailing flag ("12.99 T", "12.99 FS").
    if let Some((head, last)) = rest.rsplit_once(char::is_whitespace)
        && !last.is_empty() && last.len() <= 2 && last.chars().all(|c| c.is_ascii_alphabetic()) {
            rest = head.trim_end();
        }
    let start = rest.rfind(char::is_whitespace).map_or(0, |i| i + 1);
    let mut tok = &rest[start..];
    let head = &rest[..start];
    // A flag glued on ("12.99T").
    let trimmed = tok.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    if tok.len() - trimmed.len() <= 2 {
        tok = trimmed;
    }
    let mut neg = false;
    if let Some(t) = tok.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
        neg = true;
        tok = t;
    }
    if let Some(t) = tok.strip_suffix('-') {
        neg = true;
        tok = t;
    }
    if let Some(t) = tok.strip_prefix('-') {
        neg = true;
        tok = t;
    }
    let tok = tok.trim_start_matches(['$', '€', '£', '₹']);
    // Exactly two decimals after '.' or ','.
    if tok.len() < 4 {
        return None;
    }
    let (whole, frac) = tok.split_at(tok.len() - 3);
    let sep = frac.as_bytes()[0];
    if sep != b'.' && sep != b',' {
        return None;
    }
    let frac = &frac[1..];
    let whole: String = whole.chars().filter(|c| *c != ',' && *c != '.').collect();
    if whole.is_empty() || !whole.chars().all(|c| c.is_ascii_digit()) || !frac.chars().all(|c| c.is_ascii_digit()) || whole.len() > 7 {
        return None;
    }
    let cents = whole.parse::<i64>().ok()? * 100 + frac.parse::<i64>().ok()?;
    let head = head.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '$' | ':' | '.' | '-' | '…')).trim();
    Some((if neg { -cents } else { cents }, head))
}

fn has_word(s: &str, words: &[&str]) -> bool {
    s.split(|c: char| !c.is_alphanumeric()).any(|w| words.contains(&w))
}

/// Pick items, tax, tip, fees and totals out of a receipt's text.
pub fn parse_text(text: &str) -> Parsed {
    let mut p = Parsed { text: text.to_string(), ..Default::default() };
    let mut after_total = false;
    for raw in text.lines() {
        let line = raw.trim();
        let Some((cents, name)) = trailing_amount(line) else { continue };
        let lower = name.to_lowercase();
        let name = name.trim_matches(|c: char| !c.is_alphanumeric() && c != ')' && c != '%').to_string();

        if lower.contains("subtotal") || lower.contains("sub total") || lower.contains("sub-total") {
            p.subtotal.get_or_insert(cents);
            continue;
        }
        if has_word(&lower, &["total", "due"]) || lower.contains("amount due") || lower.contains("balance due") {
            // The first total wins; "total with tip" lines come after it.
            if p.total.is_none() {
                p.total = Some(cents);
            }
            after_total = true;
            continue;
        }
        // After the total: payment details and suggested-tip tables.
        if after_total {
            continue;
        }
        if has_word(&lower, &["visa", "mastercard", "amex", "discover", "cash", "change", "tender", "payment", "paid", "auth", "approval", "debit", "credit", "card", "balance"]) {
            continue;
        }
        let kind = if has_word(&lower, &["tax", "gst", "hst", "pst", "vat"]) || lower.contains("sales tax") {
            Kind::Tax
        } else if has_word(&lower, &["tip", "gratuity"]) {
            Kind::Tip
        } else if has_word(&lower, &["discount", "coupon", "promo", "savings", "off", "comp"]) || cents < 0 {
            Kind::Discount
        } else if has_word(&lower, &["fee", "fees", "surcharge", "service", "delivery"]) {
            Kind::Fee
        } else {
            Kind::Item
        };
        if cents == 0 || name.is_empty() && kind == Kind::Item {
            continue;
        }
        let cents = if kind == Kind::Discount { -cents.abs() } else { cents };
        p.lines.push(Line { kind, name, cents, shares: Default::default() });
    }
    check(&mut p);
    p
}

/// Compare what was read with the receipt's own subtotal and total.
fn check(p: &mut Parsed) {
    let items: i64 = p.lines.iter().filter(|l| l.kind == Kind::Item).map(|l| l.cents).sum();
    let discounts: i64 = p.lines.iter().filter(|l| l.kind == Kind::Discount).map(|l| l.cents).sum();
    let all: i64 = p.lines.iter().map(|l| l.cents).sum();
    // Some bills take discounts off before the subtotal, some after.
    let sub_ok = |s: i64| s == items || s == items + discounts;
    if let Some(sub) = p.subtotal
        && !sub_ok(sub) {
            p.notes.push(format!(
                "The items add up to {} but the bill's subtotal is {}. Check for a missed or misread line.",
                crate::money::fmt(items),
                crate::money::fmt(sub)
            ));
        }
    if let Some(total) = p.total
        && total != all && p.subtotal.is_none_or(sub_ok) {
            p.notes.push(format!("The lines add up to {} but the bill's total is {}.", crate::money::fmt(all), crate::money::fmt(total)));
        }
    if p.lines.is_empty() {
        p.notes.push("No priced lines were found. Add the items by hand.".into());
    }
}

// ------------------------------------------------------------------ Claude

const PROMPT: &str = "This is a restaurant or shop bill. Read it and reply with only a JSON object, no prose:
{\"items\": [{\"name\": string, \"amount\": number}], \"tax\": [{\"name\": string, \"amount\": number}],
 \"tip\": [{\"name\": string, \"amount\": number}], \"fees\": [{\"name\": string, \"amount\": number}],
 \"discounts\": [{\"name\": string, \"amount\": number}], \"subtotal\": number|null, \"total\": number|null}
Amounts are in the bill's currency as plain numbers (12.5, not \"$12.50\"). An item's amount is its line total
(quantity times unit price); put the quantity in its name, e.g. \"2 × Garlic naan\". Discounts are positive numbers.
Leave out payment and card lines and suggested-tip tables. Include a tip only if one was actually added (printed or
handwritten). Use empty lists when there is nothing of a kind.";

#[derive(Deserialize, Default)]
struct ClaudeBill {
    #[serde(default)]
    items: Vec<ClaudeLine>,
    #[serde(default)]
    tax: Vec<ClaudeLine>,
    #[serde(default)]
    tip: Vec<ClaudeLine>,
    #[serde(default)]
    fees: Vec<ClaudeLine>,
    #[serde(default)]
    discounts: Vec<ClaudeLine>,
    subtotal: Option<f64>,
    total: Option<f64>,
}

#[derive(Deserialize)]
struct ClaudeLine {
    #[serde(default)]
    name: String,
    amount: f64,
}

async fn read_with_claude(api_key: &str, model: &str, base_url: &str, bytes: &[u8], content_type: &str) -> Result<Parsed> {
    use base64::Engine;
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    let block = if content_type == "application/pdf" {
        json!({"type": "document", "source": {"type": "base64", "media_type": content_type, "data": data}})
    } else {
        json!({"type": "image", "source": {"type": "base64", "media_type": content_type, "data": data}})
    };
    let body = json!({
        "model": model,
        "max_tokens": 4096,
        "messages": [{"role": "user", "content": [block, {"type": "text", "text": PROMPT}]}],
    });
    let resp = reqwest::Client::new()
        .post(format!("{base_url}/v1/messages"))
        .timeout(Duration::from_secs(120))
        .header("x-api-key", api_key)
        .header("anthropic-version", "2023-06-01")
        .json(&body)
        .send()
        .await
        .context("reaching Anthropic's API")?;
    let status = resp.status();
    let v: serde_json::Value = resp.json().await.context("reading Anthropic's answer")?;
    if !status.is_success() {
        let msg = v["error"]["message"].as_str().unwrap_or("unknown error");
        bail!("Anthropic's API refused the bill ({status}): {msg}");
    }
    let text: String = v["content"].as_array().into_iter().flatten().filter_map(|b| b["text"].as_str()).collect();
    let mut p = parse_claude(&text)?;
    p.text = text;
    Ok(p)
}

fn parse_claude(text: &str) -> Result<Parsed> {
    let (Some(a), Some(b)) = (text.find('{'), text.rfind('}')) else { bail!("The bill reader didn't return any lines.") };
    let bill: ClaudeBill = serde_json::from_str(&text[a..=b]).context("The bill reader's answer wasn't valid JSON")?;
    let cents = |d: f64| crate::money::dollars_to_cents(d);
    let mut p = Parsed { subtotal: bill.subtotal.map(cents), total: bill.total.map(cents), ..Default::default() };
    for (kind, list) in [(Kind::Item, bill.items), (Kind::Tax, bill.tax), (Kind::Tip, bill.tip), (Kind::Fee, bill.fees), (Kind::Discount, bill.discounts)] {
        for l in list {
            let mut c = cents(l.amount);
            if kind == Kind::Discount {
                c = -c.abs();
            }
            if c == 0 {
                continue;
            }
            let name = if l.name.trim().is_empty() { format!("{kind:?}") } else { l.name.trim().to_string() };
            p.lines.push(Line { kind, name, cents: c, shares: Default::default() });
        }
    }
    check(&mut p);
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_at_line_ends() {
        assert_eq!(trailing_amount("Chicken Tikka 18.99"), Some((1899, "Chicken Tikka")));
        assert_eq!(trailing_amount("2 Garlic Naan   $7.00 T"), Some((700, "2 Garlic Naan")));
        assert_eq!(trailing_amount("Mango Lassi 4.50F"), Some((450, "Mango Lassi")));
        assert_eq!(trailing_amount("Coupon (3.00)"), Some((-300, "Coupon")));
        assert_eq!(trailing_amount("Promo 3.00-"), Some((-300, "Promo")));
        assert_eq!(trailing_amount("Catering 1,204.50"), Some((120450, "Catering")));
        assert_eq!(trailing_amount("Bière 12,99"), Some((1299, "Bière")));
        assert_eq!(trailing_amount("Subtotal: ........ 41.00"), Some((4100, "Subtotal")));
        assert_eq!(trailing_amount("Table 12"), None);
        assert_eq!(trailing_amount("Tel 512-555-0199"), None);
        assert_eq!(trailing_amount("12/14/2026 7:42 PM"), None);
    }

    #[test]
    fn restaurant_bill() {
        let text = "\
TAJ PALACE
1200 Lamar Blvd, Austin TX
Server: Priya   Table 12
12/14/2026 7:42 PM

1 Paneer Tikka Masala     18.99
2 Garlic Naan              7.00
  no butter
1 Chicken Biryani         21.50
1 Mango Lassi              4.50 F
Happy hour discount       -2.00

Subtotal                  49.99
Sales Tax 8.25%            4.12
Total                     54.11

VISA ************1234     54.11
Suggested tip:
18%  9.00
20% 10.00
";
        let p = parse_text(text);
        let got: Vec<(Kind, &str, i64)> = p.lines.iter().map(|l| (l.kind, l.name.as_str(), l.cents)).collect();
        assert_eq!(
            got,
            vec![
                (Kind::Item, "1 Paneer Tikka Masala", 1899),
                (Kind::Item, "2 Garlic Naan", 700),
                (Kind::Item, "1 Chicken Biryani", 2150),
                (Kind::Item, "1 Mango Lassi", 450),
                (Kind::Discount, "Happy hour discount", -200),
                (Kind::Tax, "Sales Tax 8.25%", 412),
            ]
        );
        assert_eq!(p.subtotal, Some(4999));
        assert_eq!(p.total, Some(5411));
        // The subtotal is taken after the discount here; that still checks out.
        assert!(p.notes.is_empty(), "{:?}", p.notes);
        assert!(!p.has_tip());
    }

    #[test]
    fn tips_fees_and_clean_totals() {
        let p = parse_text("Burger 15.00\nFries 5.00\nSubtotal 20.00\nService charge 3.00\nTax 1.65\nTip 4.00\nTotal 28.65\nChange 0.00");
        assert_eq!(p.lines.iter().map(|l| l.kind).collect::<Vec<_>>(), vec![Kind::Item, Kind::Item, Kind::Fee, Kind::Tax, Kind::Tip]);
        assert!(p.notes.is_empty(), "{:?}", p.notes);
        assert!(p.has_tip());
        assert!(parse_text("nothing here").notes[0].contains("No priced lines"));
    }

    #[test]
    fn claude_json() {
        let p = parse_claude(
            "Here you go:\n{\"items\":[{\"name\":\"2 × Naan\",\"amount\":7},{\"name\":\"Curry\",\"amount\":18.99}],\"tax\":[{\"name\":\"Tax\",\"amount\":2.15}],
             \"tip\":[],\"fees\":[],\"discounts\":[{\"name\":\"HH\",\"amount\":2}],\"subtotal\":25.99,\"total\":26.14}",
        )
        .unwrap();
        assert_eq!(p.lines.len(), 4);
        assert_eq!(p.lines[3].cents, -200);
        assert_eq!(p.total, Some(2614));
        assert!(p.notes.is_empty(), "{:?}", p.notes);
        assert!(parse_claude("sorry").is_err());
    }
}
