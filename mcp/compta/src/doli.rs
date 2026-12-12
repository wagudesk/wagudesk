//! A small client of Dolibarr's REST API (`/api/index.php`, `DOLAPIKEY`),
//! and the plain-text summaries the assistant reads.

use serde_json::Value;
use std::time::Duration;

pub struct Dolibarr {
    base: String,
    key: String,
    http: reqwest::Client,
}

impl Dolibarr {
    /// `url`: the Dolibarr site (https://compta.example.com); the API is under /api/index.php.
    pub fn new(url: &str, key: &str) -> Self {
        let base = format!("{}/api/index.php", url.trim_end_matches('/'));
        let http = reqwest::Client::builder().timeout(Duration::from_secs(30)).build().expect("http client");
        Self { base, key: key.to_string(), http }
    }

    pub fn configured(&self) -> bool {
        !self.key.is_empty() && self.base.starts_with("http")
    }

    async fn send(&self, method: reqwest::Method, path: &str, query: &[(&str, String)], body: Option<Value>) -> Result<Option<Value>, String> {
        if !self.configured() {
            return Err("accounting is not connected yet (no Dolibarr URL or API key): tell the user to ask their wagudesk operator".into());
        }
        let mut req = self.http.request(method, format!("{}{path}", self.base)).header("DOLAPIKEY", &self.key).header("Accept", "application/json").query(query);
        if let Some(b) = body {
            req = req.json(&b);
        }
        let r = req.send().await.map_err(|e| format!("Dolibarr unreachable: {}", e.without_url()))?;
        let status = r.status();
        let text = r.text().await.map_err(|e| format!("Dolibarr: {}", e.without_url()))?;
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::String(text));
        if status.is_success() {
            return Ok(Some(v));
        }
        // Lists answer 404 when empty.
        if status == reqwest::StatusCode::NOT_FOUND && query.iter().any(|(k, _)| *k == "limit") {
            return Ok(None);
        }
        // Only the message: Dolibarr may add a `debug` block (file, line).
        let msg = v.pointer("/error/message").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| match &v {
            Value::String(s) => s.chars().take(300).collect(),
            _ => String::new(),
        });
        Err(format!("Dolibarr {}: {msg}", status.as_u16()))
    }

    pub async fn get(&self, path: &str, query: &[(&str, String)]) -> Result<Option<Value>, String> {
        self.send(reqwest::Method::GET, path, query, None).await
    }
    pub async fn post(&self, path: &str, body: Value) -> Result<Value, String> {
        self.send(reqwest::Method::POST, path, &[], Some(body)).await.map(|v| v.unwrap_or(Value::Null))
    }
}

/// Text for a Dolibarr `sqlfilters` LIKE: letters, digits, spaces and . - _ @ only.
pub fn like(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric() || " .-_@".contains(*c)).take(60).collect::<String>().trim().to_string()
}

/// "YYYY-MM-DD" -> Unix time at noon UTC (Dolibarr stores dates as timestamps;
/// noon keeps the same day in any European time zone).
pub fn date_ts(d: &str) -> Result<i64, String> {
    let bad = || format!("date must be YYYY-MM-DD: {d:?}");
    let p: Vec<i64> = d.split('-').map(|x| x.parse::<i64>().map_err(|_| bad())).collect::<Result<_, _>>()?;
    let [y, m, dd] = p[..] else { return Err(bad()) };
    if !(1970..=2100).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&dd) {
        return Err(bad());
    }
    // Days from civil (H. Hinnant).
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + dd - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Ok((era * 146097 + doe - 719468) * 86400 + 12 * 3600)
}

/// Unix time -> "YYYY-MM-DD" (UTC).
pub fn ts_date(v: &Value) -> String {
    let Some(t) = v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())) else { return "-".into() };
    let z = t.div_euclid(86400) + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn s(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(x)) => x.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

/// An amount with 2 decimals ("1234.5" -> "1234.50").
pub fn amount(v: &Value, k: &str) -> String {
    let x = s(v, k);
    x.parse::<f64>().map(|f| format!("{f:.2}")).unwrap_or(x)
}

/// The document's status code (`status`, or `statut` in older objects).
fn status(v: &Value) -> String {
    let st = s(v, "status");
    if st.is_empty() { s(v, "statut") } else { st }
}

pub fn proposal_status(v: &Value) -> &'static str {
    match status(v).as_str() {
        "0" => "draft",
        "1" => "validated (sent, awaiting signature)",
        "2" => "signed",
        "3" => "refused",
        "4" => "billed",
        _ => "?",
    }
}

pub fn invoice_status(v: &Value) -> &'static str {
    match (status(v).as_str(), s(v, "paye").as_str()) {
        ("0", _) => "draft",
        (_, "1") | ("2", _) => "paid",
        ("1", _) => "unpaid",
        ("3", _) => "abandoned",
        _ => "?",
    }
}

/// The due date (YYYY-MM-DD) of an invoice that is past it with an amount
/// left to pay on `today` (YYYY-MM-DD), else None: a draft, a paid or
/// abandoned (cancelled) one, one with no due date or nothing left.
pub fn overdue(v: &Value, today: &str) -> Option<String> {
    if invoice_status(v) != "unpaid" {
        return None;
    }
    let due = v.get("date_lim_reglement").filter(|d| !d.is_null() && d.as_str() != Some(""))?;
    let due = ts_date(due);
    (due != "-" && due.as_str() < today && remaining(v) > 0.005).then_some(due)
}

/// What is left to pay: `remaintopay` (an invoice read alone), else the
/// total (a list's entry, unpaid).
pub fn remaining(v: &Value) -> f64 {
    let r = s(v, "remaintopay");
    let r = if r.is_empty() { s(v, "total_ttc") } else { r };
    r.parse().unwrap_or(0.0)
}

/// Days from one YYYY-MM-DD to another.
pub fn days_between(from: &str, to: &str) -> i64 {
    match (date_ts(from), date_ts(to)) {
        (Ok(a), Ok(b)) => (b - a) / 86400,
        _ => 0,
    }
}

pub fn thirdparty_line(t: &Value) -> String {
    let mut out = format!("#{} {}", s(t, "id"), s(t, "name"));
    for (k, label) in [("code_client", "code"), ("email", "email"), ("phone", "tel"), ("town", "town")] {
        let x = s(t, k);
        if !x.is_empty() {
            out.push_str(&format!(" · {label} {x}"));
        }
    }
    out
}

pub fn thirdparty_detail(t: &Value) -> String {
    let mut out = thirdparty_line(t);
    let addr = [s(t, "address"), format!("{} {}", s(t, "zip"), s(t, "town")).trim().to_string(), s(t, "country_code")]
        .into_iter()
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    if !addr.is_empty() {
        out.push_str(&format!("\naddress: {}", addr.replace("\r\n", ", ").replace('\n', ", ")));
    }
    for (k, label) in [("tva_intra", "VAT number"), ("idprof1", "business id (IDE)"), ("note_public", "public note")] {
        let x = s(t, k);
        if !x.is_empty() {
            out.push_str(&format!("\n{label}: {x}"));
        }
    }
    out
}

fn lines(v: &Value) -> String {
    let Some(ls) = v.get("lines").and_then(Value::as_array) else { return String::new() };
    let mut out = String::new();
    for l in ls {
        let desc = [s(l, "product_ref"), s(l, "product_label"), s(l, "desc")]
            .into_iter()
            .filter(|x| !x.is_empty())
            .collect::<Vec<_>>()
            .join(" — ");
        out.push_str(&format!(
            "\n  - {} × {} HT, VAT {}% = {} TTC: {}",
            s(l, "qty"),
            amount(l, "subprice"),
            amount(l, "tva_tx"),
            amount(l, "total_ttc"),
            desc.replace("\r\n", " ").replace('\n', " ")
        ));
    }
    out
}

pub fn doc_line(v: &Value, status: &str) -> String {
    format!(
        "#{} {} · thirdparty #{} · {} · {} HT / {} TTC · {status}",
        s(v, "id"),
        s(v, "ref"),
        s(v, "socid"),
        ts_date(v.get("date").unwrap_or(&Value::Null)),
        amount(v, "total_ht"),
        amount(v, "total_ttc"),
    )
}

pub fn doc_detail(v: &Value, status: &str) -> String {
    let mut out = doc_line(v, status);
    let due = v.get("date_lim_reglement").or_else(|| v.get("fin_validite"));
    if let Some(d) = due.filter(|d| !d.is_null() && d.as_str() != Some("")) {
        out.push_str(&format!("\ndue / valid until: {}", ts_date(d)));
    }
    let rest = s(v, "remaintopay");
    if !rest.is_empty() {
        out.push_str(&format!("\nremaining to pay: {}", amount(v, "remaintopay")));
    }
    for (k, label) in [("ref_client", "customer reference"), ("note_public", "public note")] {
        let x = s(v, k);
        if !x.is_empty() {
            out.push_str(&format!("\n{label}: {x}"));
        }
    }
    let l = lines(v);
    if !l.is_empty() {
        out.push_str("\nlines:");
        out.push_str(&l);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn dates() {
        assert_eq!(date_ts("1970-01-01").unwrap(), 12 * 3600);
        for d in ["2026-12-09", "2024-02-29", "2000-03-01", "2099-12-31"] {
            assert_eq!(ts_date(&json!(date_ts(d).unwrap())), d);
        }
        assert!(date_ts("2026-13-01").is_err());
        assert!(date_ts("09.12.2026").is_err());
    }
    #[test]
    fn overdue_invoices() {
        let due = |d: &str| json!(date_ts(d).unwrap());
        let unpaid = json!({"status": "1", "paye": "0", "date_lim_reglement": due("2026-12-01"), "total_ttc": "120", "remaintopay": "20.5"});
        assert_eq!(overdue(&unpaid, "2026-12-12").as_deref(), Some("2026-12-01"));
        assert_eq!(overdue(&unpaid, "2026-12-01"), None, "due today: not late yet");
        let paid = json!({"status": "2", "paye": "1", "date_lim_reglement": due("2026-12-01"), "total_ttc": "120", "remaintopay": "0"});
        assert_eq!(overdue(&paid, "2026-12-12"), None);
        let cancelled = json!({"status": "3", "paye": "0", "date_lim_reglement": due("2026-12-01"), "total_ttc": "120"});
        assert_eq!(overdue(&cancelled, "2026-12-12"), None);
        let draft = json!({"status": "0", "paye": "0", "date_lim_reglement": due("2026-12-01"), "total_ttc": "120"});
        assert_eq!(overdue(&draft, "2026-12-12"), None);
        let nothing_left = json!({"status": "1", "paye": "0", "date_lim_reglement": due("2026-12-01"), "total_ttc": "120", "remaintopay": "0"});
        assert_eq!(overdue(&nothing_left, "2026-12-12"), None);
        let no_due = json!({"status": "1", "paye": "0", "date_lim_reglement": "", "total_ttc": "120"});
        assert_eq!(overdue(&no_due, "2026-12-12"), None);
        let from_list = json!({"status": "1", "paye": "0", "date_lim_reglement": due("2026-11-30"), "total_ttc": "99.90"});
        assert_eq!(remaining(&from_list), 99.9);
        assert_eq!(days_between("2026-11-30", "2026-12-12"), 12);
    }
    #[test]
    fn like_strips() {
        assert_eq!(like("o'neil) or (1=1"), "oneil or 11");
    }
}
