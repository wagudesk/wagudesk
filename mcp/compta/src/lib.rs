//! mcp-compta — wagudesk MCP server: the customer's accounting, in Dolibarr.
//!
//! Its own container, beside mcp-site and mcp-vm. Reads (customers, quotes,
//! invoices, products, payment setup) for every user; writes (create a
//! customer, a quote, an invoice; validate; record a payment) for admins
//! only, and only with `confirmed: true`: the assistant asks first and the
//! user says yes (the persona says so too).
//!
//! - `/mcp`    MCP (streamable HTTP) for the agent (wgd-agent), inside the stack only.
//!             Auth as mcp-site: a bearer per user, its SHA-256 in MCP_USERS_FILE
//!             ([{sha256, login, email, role}], re-read on each request).
//! - `/health` open.
//!
//! Dolibarr: DOLIBARR_URL (the site, e.g. https://compta.example.com) and
//! DOLIBARR_API_KEY (a dedicated Dolibarr user's key: its rights bound what
//! this server can do). Without them the tools answer "not connected".

mod doli;

use doli::{Dolibarr, amount, days_between, doc_detail, doc_line, invoice_status, like, overdue, proposal_status, remaining, s, thirdparty_detail, thirdparty_line, ts_date};
use rmcp::{
    ServerHandler,
    handler::server::{router::tool::ToolRouter, tool::Extension, wrapper::Parameters},
    model::{ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
    transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager},
};
use std::sync::Arc;

use axum::{
    extract::Request,
    http::StatusCode,
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// The authenticated caller, put in the request extensions by `auth`.
#[derive(Debug, Clone, Deserialize)]
pub struct Caller {
    pub login: String,
    #[allow(dead_code)]
    pub email: String,
    pub role: String,
}

#[derive(Deserialize)]
struct UserRecord {
    sha256: String,
    #[serde(flatten)]
    caller: Caller,
}

fn users_file() -> String {
    std::env::var("MCP_USERS_FILE").unwrap_or_else(|_| "/etc/wgd/users.json".into())
}

/// Fail closed: no file, unreadable file or unknown token -> 401.
async fn auth(mut req: Request, next: Next) -> Response {
    let bearer = req
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|t| !t.is_empty());
    let Some(bearer) = bearer else {
        return (StatusCode::UNAUTHORIZED, "bearer required").into_response();
    };
    let digest = hex::encode(Sha256::digest(bearer.as_bytes()));
    let users: Vec<UserRecord> = match std::fs::read_to_string(users_file()) {
        Ok(s) => serde_json::from_str(&s).unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    match users.into_iter().find(|u| u.sha256 == digest) {
        Some(u) => {
            req.extensions_mut().insert(u.caller);
            next.run(req).await
        }
        None => {
            tracing::warn!("rejected an unknown bearer");
            (StatusCode::UNAUTHORIZED, "unknown bearer").into_response()
        }
    }
}

fn caller(parts: &http::request::Parts) -> Result<Caller, String> {
    parts.extensions.get::<Caller>().cloned().ok_or_else(|| "unauthenticated caller".to_string())
}

#[derive(Deserialize, JsonSchema)]
struct ListArgs {
    /// Words to look for (name, reference, email…). Empty: the most recent.
    #[serde(default)]
    search: Option<String>,
    /// How many (default 20, at most 100).
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
struct IdArgs {
    /// Dolibarr id (the number after #).
    id: u64,
}

#[derive(Deserialize, JsonSchema)]
struct OverdueArgs {
    /// Only this invoice (Dolibarr id): to check it again just before acting on it.
    #[serde(default)]
    id: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
struct DocListArgs {
    /// Only this customer's (thirdparty id).
    #[serde(default)]
    thirdparty_id: Option<u64>,
    /// Quotes: draft | validated | signed | refused | billed. Invoices: draft | unpaid | paid | cancelled.
    #[serde(default)]
    status: Option<String>,
    /// How many, most recent first (default 20, at most 100).
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
struct NewThirdparty {
    /// Company or person name.
    name: String,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    phone: Option<String>,
    /// Street and number.
    #[serde(default)]
    address: Option<String>,
    #[serde(default)]
    zip: Option<String>,
    #[serde(default)]
    town: Option<String>,
    /// ISO country code, e.g. CH, FR, LU (default CH).
    #[serde(default)]
    country_code: Option<String>,
    /// VAT number, if any.
    #[serde(default)]
    vat_number: Option<String>,
    #[doc = "Set to true on the call that writes, after showing the user exactly what will be written (the chat asks them to confirm that call)."]
    confirmed: bool,
}

#[derive(Deserialize, JsonSchema, Clone)]
struct Line {
    /// What is sold (shown on the document).
    description: String,
    /// Quantity (hours, days, units…).
    qty: f64,
    /// Unit price excluding VAT (HT), in the company's currency.
    unit_price: f64,
    /// VAT rate in percent, e.g. 8.1 (Switzerland), 0 if not subject to VAT.
    vat_rate: f64,
    /// A product or service of the catalogue (compta_products), optional.
    #[serde(default)]
    product_id: Option<u64>,
    /// true: a physical product; false (default): a service.
    #[serde(default)]
    is_product: bool,
}

impl Line {
    fn json(&self) -> Value {
        let mut l = json!({
            "desc": self.description,
            "qty": self.qty,
            "subprice": self.unit_price,
            "tva_tx": self.vat_rate,
            "product_type": if self.is_product { 0 } else { 1 },
        });
        if let Some(p) = self.product_id {
            l["fk_product"] = json!(p);
        }
        l
    }
}

#[derive(Deserialize, JsonSchema)]
struct NewProposal {
    /// The customer (thirdparty id).
    thirdparty_id: u64,
    /// Date of the quote, YYYY-MM-DD (default today).
    #[serde(default)]
    date: Option<String>,
    /// Days the quote stays valid (default 30).
    #[serde(default)]
    validity_days: Option<u32>,
    /// The lines of the quote.
    lines: Vec<Line>,
    /// Note printed on the document.
    #[serde(default)]
    public_note: Option<String>,
    #[doc = "Set to true on the call that writes, after showing the user exactly what will be written (the chat asks them to confirm that call)."]
    confirmed: bool,
}

#[derive(Deserialize, JsonSchema)]
struct NewInvoice {
    /// The customer (thirdparty id).
    thirdparty_id: u64,
    /// Invoice date, YYYY-MM-DD (default today).
    #[serde(default)]
    date: Option<String>,
    /// The lines. When from_proposal_id is given and lines is empty, the quote's lines are copied.
    #[serde(default)]
    lines: Vec<Line>,
    /// Bill this quote: copies its lines (unless lines are given), links the invoice to it and marks the quote billed.
    #[serde(default)]
    from_proposal_id: Option<u64>,
    /// Note printed on the document.
    #[serde(default)]
    public_note: Option<String>,
    #[doc = "Set to true on the call that writes, after showing the user exactly what will be written (the chat asks them to confirm that call)."]
    confirmed: bool,
}

#[derive(Deserialize, JsonSchema)]
struct ConfirmId {
    /// Dolibarr id (the number after #).
    id: u64,
    #[doc = "Set to true on the call that writes, after showing the user exactly what will be written (the chat asks them to confirm that call)."]
    confirmed: bool,
}

#[derive(Deserialize, JsonSchema)]
struct CloseProposal {
    /// Dolibarr id of a validated quote.
    id: u64,
    /// true: the customer signed (accepted); false: refused.
    signed: bool,
    #[doc = "Set to true on the call that writes, after showing the user exactly what will be written (the chat asks them to confirm that call)."]
    confirmed: bool,
}

#[derive(Deserialize, JsonSchema)]
struct NewPayment {
    /// The invoice (validated, unpaid).
    invoice_id: u64,
    /// Payment date, YYYY-MM-DD.
    date: String,
    /// Amount received. Omit to settle the whole remaining amount.
    #[serde(default)]
    amount: Option<f64>,
    /// Payment type id (compta_payment_setup).
    payment_type_id: u64,
    /// Bank account id that received it (compta_payment_setup).
    bank_account_id: u64,
    /// Bank reference, cheque number…
    #[serde(default)]
    reference: Option<String>,
    #[doc = "Set to true on the call that writes, after showing the user exactly what will be written (the chat asks them to confirm that call)."]
    confirmed: bool,
}

#[derive(Deserialize, JsonSchema)]
struct NoArgs {}

#[derive(Clone)]
struct Compta {
    doli: Arc<Dolibarr>,
    #[allow(dead_code)]
    tool_router: ToolRouter<Self>,
}

fn limit(l: Option<u32>) -> String {
    l.unwrap_or(20).clamp(1, 100).to_string()
}

fn list_out(what: &str, items: Option<Value>, line: impl Fn(&Value) -> String) -> String {
    let items: Vec<Value> = items.and_then(|v| v.as_array().cloned()).unwrap_or_default();
    if items.is_empty() {
        return format!("no {what} found");
    }
    let mut out = format!("{} {what}:", items.len());
    for i in &items {
        out.push_str("\n");
        out.push_str(&line(i));
    }
    out
}

fn today() -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    now - now.rem_euclid(86400) + 12 * 3600
}

fn id_of(v: &Value) -> Result<u64, String> {
    v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).ok_or_else(|| format!("unexpected answer from Dolibarr: {v}"))
}

#[tool_router]
impl Compta {
    fn new(doli: Arc<Dolibarr>) -> Self {
        Self { doli, tool_router: Self::tool_router() }
    }

    /// Writes: admins only, and the user said yes.
    fn may_write(&self, parts: &http::request::Parts, confirmed: bool, what: &str) -> Result<Caller, String> {
        let c = caller(parts)?;
        if c.role != "admin" {
            return Err(format!("{what}: only an admin of the team may write to the accounting ({} is {})", c.login, c.role));
        }
        if !confirmed {
            return Err(format!("{what}: not done. Show the user exactly what will be written, then call again with confirmed: true (the chat asks the user to confirm that call; don't also ask in text)"));
        }
        tracing::info!(login = c.login, what, "write");
        Ok(c)
    }

    async fn proposal(&self, id: u64) -> Result<Value, String> {
        self.doli.get(&format!("/proposals/{id}"), &[]).await?.ok_or_else(|| format!("no quote #{id}"))
    }
    async fn invoice(&self, id: u64) -> Result<Value, String> {
        self.doli.get(&format!("/invoices/{id}"), &[]).await?.ok_or_else(|| format!("no invoice #{id}"))
    }

    #[tool(description = "Accounting (Dolibarr): find customers and suppliers (thirdparties) by name, code or email. Returns their ids for the other compta_* tools.")]
    async fn compta_thirdparties(&self, Parameters(a): Parameters<ListArgs>) -> Result<String, String> {
        let mut q = vec![("limit", limit(a.limit)), ("sortfield", "t.nom".into()), ("sortorder", "ASC".into())];
        if let Some(w) = a.search.as_deref().map(like).filter(|w| !w.is_empty()) {
            q.push(("sqlfilters", format!("(t.nom:like:'%{w}%') or (t.code_client:like:'%{w}%') or (t.email:like:'%{w}%')")));
        }
        Ok(list_out("thirdparties", self.doli.get("/thirdparties", &q).await?, thirdparty_line))
    }

    #[tool(description = "Accounting (Dolibarr): one customer's details (address, VAT number, notes).")]
    async fn compta_thirdparty(&self, Parameters(a): Parameters<IdArgs>) -> Result<String, String> {
        let t = self.doli.get(&format!("/thirdparties/{}", a.id), &[]).await?.ok_or_else(|| format!("no thirdparty #{}", a.id))?;
        Ok(thirdparty_detail(&t))
    }

    #[tool(description = "Accounting (Dolibarr): the catalogue of products and services (ref, label, price HT, VAT rate).")]
    async fn compta_products(&self, Parameters(a): Parameters<ListArgs>) -> Result<String, String> {
        let mut q = vec![("limit", limit(a.limit)), ("sortfield", "t.ref".into()), ("sortorder", "ASC".into())];
        if let Some(w) = a.search.as_deref().map(like).filter(|w| !w.is_empty()) {
            q.push(("sqlfilters", format!("(t.ref:like:'%{w}%') or (t.label:like:'%{w}%')")));
        }
        Ok(list_out("products/services", self.doli.get("/products", &q).await?, |p| {
            format!(
                "#{} {} — {} · {} HT · VAT {}% · {}",
                s(p, "id"),
                s(p, "ref"),
                s(p, "label"),
                amount(p, "price"),
                amount(p, "tva_tx"),
                if s(p, "type") == "1" { "service" } else { "product" }
            )
        }))
    }

    #[tool(description = "Accounting (Dolibarr): quotes (proposals), most recent first, optionally for one customer or one status.")]
    async fn compta_proposals(&self, Parameters(a): Parameters<DocListArgs>) -> Result<String, String> {
        let mut q = vec![("limit", limit(a.limit)), ("sortfield", "t.rowid".into()), ("sortorder", "DESC".into())];
        if let Some(t) = a.thirdparty_id {
            q.push(("thirdparty_ids", t.to_string()));
        }
        if let Some(st) = a.status.as_deref() {
            let n = match st {
                "draft" => 0,
                "validated" => 1,
                "signed" => 2,
                "refused" => 3,
                "billed" => 4,
                _ => return Err("status: draft | validated | signed | refused | billed".into()),
            };
            q.push(("sqlfilters", format!("(t.fk_statut:=:{n})")));
        }
        Ok(list_out("quotes", self.doli.get("/proposals", &q).await?, |p| doc_line(p, proposal_status(p))))
    }

    #[tool(description = "Accounting (Dolibarr): one quote with its lines.")]
    async fn compta_proposal(&self, Parameters(a): Parameters<IdArgs>) -> Result<String, String> {
        let p = self.proposal(a.id).await?;
        Ok(doc_detail(&p, proposal_status(&p)))
    }

    #[tool(description = "Accounting (Dolibarr): customer invoices, most recent first, optionally for one customer or one status (draft, unpaid, paid, cancelled).")]
    async fn compta_invoices(&self, Parameters(a): Parameters<DocListArgs>) -> Result<String, String> {
        let mut q = vec![("limit", limit(a.limit)), ("sortfield", "t.rowid".into()), ("sortorder", "DESC".into())];
        if let Some(t) = a.thirdparty_id {
            q.push(("thirdparty_ids", t.to_string()));
        }
        if let Some(st) = a.status.as_deref() {
            if !["draft", "unpaid", "paid", "cancelled"].contains(&st) {
                return Err("status: draft | unpaid | paid | cancelled".into());
            }
            q.push(("status", st.into()));
        }
        Ok(list_out("invoices", self.doli.get("/invoices", &q).await?, |i| doc_line(i, invoice_status(i))))
    }

    #[tool(description = "Accounting (Dolibarr): one invoice with its lines, remaining amount and payments.")]
    async fn compta_invoice(&self, Parameters(a): Parameters<IdArgs>) -> Result<String, String> {
        let i = self.invoice(a.id).await?;
        let mut out = doc_detail(&i, invoice_status(&i));
        if let Some(Value::Array(ps)) = self.doli.get(&format!("/invoices/{}/payments", a.id), &[]).await.ok().flatten() {
            if !ps.is_empty() {
                out.push_str("\npayments:");
                for p in ps {
                    out.push_str(&format!("\n  - {} {} ({}) {}", s(&p, "date").get(..10).unwrap_or(""), amount(&p, "amount"), s(&p, "type"), s(&p, "num")));
                }
            }
        }
        Ok(out)
    }

    #[tool(description = "Accounting (Dolibarr): validated customer invoices past their due date with an amount left to pay, as JSON: {today, complete, invoices: [{id, ref, customer_id, customer, email, due, days_late, total_ttc, remaining}]}; complete is false when Dolibarr had more unpaid invoices than one page (100): the list then misses some. Paid, cancelled and draft invoices are never in it. With id: that invoice only, if it still is (an empty list once paid or cancelled). Read only; wagudesk's payment reminders use it.")]
    async fn compta_overdue_invoices(&self, Parameters(a): Parameters<OverdueArgs>) -> Result<String, String> {
        let today = ts_date(&json!(today()));
        let found: Vec<Value> = match a.id {
            Some(id) => vec![self.invoice(id).await?],
            None => self
                .doli
                .get("/invoices", &[("status", "unpaid".into()), ("limit", "100".into()), ("sortfield", "t.rowid".into()), ("sortorder", "ASC".into())])
                .await?
                .and_then(|v| v.as_array().cloned())
                .unwrap_or_default(),
        };
        // A full page: there may be more (wagudesk's routines stop on it).
        let complete = a.id.is_some() || found.len() < 100;
        let mut out = Vec::new();
        for i in found.into_iter().filter(|i| overdue(i, &today).is_some()) {
            // A list's entry may lack the amount left: the invoice alone has it.
            let i = if a.id.is_some() { i } else { self.invoice(id_of(&i["id"])?).await? };
            let Some(due) = overdue(&i, &today) else { continue };
            let soc = s(&i, "socid");
            let t = self.doli.get(&format!("/thirdparties/{soc}"), &[]).await.ok().flatten().unwrap_or(Value::Null);
            out.push(json!({
                "id": id_of(&i["id"])?, "ref": s(&i, "ref"), "customer_id": soc, "customer": s(&t, "name"), "email": s(&t, "email"),
                "due": due, "days_late": days_between(&due, &today), "total_ttc": amount(&i, "total_ttc"), "remaining": format!("{:.2}", remaining(&i)),
            }));
        }
        Ok(json!({ "today": today, "complete": complete, "invoices": out }).to_string())
    }

    #[tool(description = "Accounting (Dolibarr): the bank accounts and payment types, with the ids compta_add_payment needs.")]
    async fn compta_payment_setup(&self, Parameters(_): Parameters<NoArgs>) -> Result<String, String> {
        let banks = self.doli.get("/bankaccounts", &[("limit", "50".into())]).await?;
        let types = self.doli.get("/setup/dictionary/payment_types", &[("limit", "100".into()), ("active", "1".into())]).await?;
        let mut out = list_out("bank accounts", banks, |b| format!("#{} {} ({})", s(b, "id"), s(b, "label"), s(b, "currency_code")));
        out.push_str("\n\n");
        out.push_str(&list_out("payment types", types, |t| format!("#{} {} ({})", s(t, "id"), s(t, "label"), s(t, "code"))));
        Ok(out)
    }

    #[tool(description = "Accounting (Dolibarr), write, admins only: create a customer (thirdparty). Show what will be written, then call with confirmed: true: the chat asks the user to confirm.")]
    async fn compta_create_thirdparty(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<NewThirdparty>) -> Result<String, String> {
        self.may_write(&parts, a.confirmed, "create a customer")?;
        let cc = a.country_code.as_deref().unwrap_or("CH").to_ascii_uppercase();
        if cc.len() != 2 || !cc.chars().all(|c| c.is_ascii_alphabetic()) {
            return Err("country_code: two letters (CH, FR, LU…)".into());
        }
        let country = self.doli.get(&format!("/setup/dictionary/countries/byCode/{cc}"), &[]).await?.ok_or_else(|| format!("unknown country {cc}"))?;
        let body = json!({
            "name": a.name, "client": 1, "code_client": "-1",
            "email": a.email, "phone": a.phone, "address": a.address, "zip": a.zip, "town": a.town,
            "country_id": s(&country, "id"), "tva_intra": a.vat_number,
        });
        let id = id_of(&self.doli.post("/thirdparties", body).await?)?;
        let t = self.doli.get(&format!("/thirdparties/{id}"), &[]).await?.unwrap_or_default();
        Ok(format!("created: {}", thirdparty_line(&t)))
    }

    #[tool(description = "Accounting (Dolibarr), write, admins only: create a draft quote (proposal) for a customer. Show what will be written (customer, lines, VAT), then call with confirmed: true: the chat asks the user to confirm. Then compta_validate_proposal gives it its number.")]
    async fn compta_create_proposal(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<NewProposal>) -> Result<String, String> {
        self.may_write(&parts, a.confirmed, "create a quote")?;
        if a.lines.is_empty() {
            return Err("a quote needs at least one line".into());
        }
        let date = a.date.as_deref().map(doli::date_ts).transpose()?.unwrap_or_else(today);
        let body = json!({
            "socid": a.thirdparty_id, "date": date, "duree_validite": a.validity_days.unwrap_or(30),
            "note_public": a.public_note, "lines": a.lines.iter().map(Line::json).collect::<Vec<_>>(),
        });
        let id = id_of(&self.doli.post("/proposals", body).await?)?;
        let p = self.proposal(id).await?;
        Ok(format!("draft quote created:\n{}", doc_detail(&p, proposal_status(&p))))
    }

    #[tool(description = "Accounting (Dolibarr), write, admins only: validate a draft quote (it gets its final number and can be sent). confirmed: true; the chat asks the user to confirm.")]
    async fn compta_validate_proposal(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<ConfirmId>) -> Result<String, String> {
        self.may_write(&parts, a.confirmed, "validate a quote")?;
        self.doli.post(&format!("/proposals/{}/validate", a.id), json!({ "notrigger": 0 })).await?;
        let p = self.proposal(a.id).await?;
        Ok(format!("validated: {}", doc_line(&p, proposal_status(&p))))
    }

    #[tool(description = "Accounting (Dolibarr), write, admins only: record a validated quote as signed (accepted) or refused by the customer. confirmed: true; the chat asks the user to confirm.")]
    async fn compta_close_proposal(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<CloseProposal>) -> Result<String, String> {
        self.may_write(&parts, a.confirmed, "close a quote")?;
        self.doli.post(&format!("/proposals/{}/close", a.id), json!({ "status": if a.signed { 2 } else { 3 }, "notrigger": 0 })).await?;
        let p = self.proposal(a.id).await?;
        Ok(format!("closed: {}", doc_line(&p, proposal_status(&p))))
    }

    #[tool(description = "Accounting (Dolibarr), write, admins only: create a draft customer invoice, from lines or from a quote (from_proposal_id). Show what will be written, then confirmed: true: the chat asks the user to confirm. Then compta_validate_invoice gives it its number.")]
    async fn compta_create_invoice(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<NewInvoice>) -> Result<String, String> {
        self.may_write(&parts, a.confirmed, "create an invoice")?;
        let date = a.date.as_deref().map(doli::date_ts).transpose()?.unwrap_or_else(today);
        let mut lines: Vec<Value> = a.lines.iter().map(Line::json).collect();
        if let Some(pid) = a.from_proposal_id {
            let p = self.proposal(pid).await?;
            if s(&p, "socid") != a.thirdparty_id.to_string() {
                return Err(format!("quote #{pid} is for thirdparty #{}, not #{}", s(&p, "socid"), a.thirdparty_id));
            }
            if lines.is_empty() {
                for l in p.get("lines").and_then(Value::as_array).cloned().unwrap_or_default() {
                    let mut nl = json!({
                        "desc": l.get("desc"), "qty": l.get("qty"), "subprice": l.get("subprice"),
                        "tva_tx": l.get("tva_tx"), "product_type": l.get("product_type"), "remise_percent": l.get("remise_percent"),
                    });
                    if let Some(fp) = l.get("fk_product").filter(|v| !v.is_null() && s(&l, "fk_product") != "0") {
                        nl["fk_product"] = fp.clone();
                    }
                    lines.push(nl);
                }
            }
        }
        if lines.is_empty() {
            return Err("an invoice needs at least one line (or from_proposal_id)".into());
        }
        let mut body = json!({ "socid": a.thirdparty_id, "type": 0, "date": date, "note_public": a.public_note, "lines": lines });
        if let Some(pid) = a.from_proposal_id {
            // Dolibarr links the two documents (Facture::create, linked_objects).
            body["linked_objects"] = json!({ "propal": pid });
        }
        let id = id_of(&self.doli.post("/invoices", body).await?)?;
        let mut note = String::new();
        if let Some(pid) = a.from_proposal_id {
            // The invoice is linked to the quote (origin, at creation); mark the quote billed.
            match self.doli.post(&format!("/proposals/{pid}/setinvoiced"), json!({})).await {
                Ok(_) => note = format!("\nquote #{pid} marked billed"),
                Err(e) => note = format!("\n(quote #{pid} not marked billed: {e})"),
            }
        }
        let i = self.invoice(id).await?;
        Ok(format!("draft invoice created:\n{}{note}", doc_detail(&i, invoice_status(&i))))
    }

    #[tool(description = "Accounting (Dolibarr), write, admins only: validate a draft invoice (it gets its final number; it can no longer be edited freely). confirmed: true; the chat asks the user to confirm.")]
    async fn compta_validate_invoice(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<ConfirmId>) -> Result<String, String> {
        self.may_write(&parts, a.confirmed, "validate an invoice")?;
        self.doli.post(&format!("/invoices/{}/validate", a.id), json!({ "idwarehouse": 0, "notrigger": 0 })).await?;
        let i = self.invoice(a.id).await?;
        Ok(format!("validated: {}", doc_line(&i, invoice_status(&i))))
    }

    #[tool(description = "Accounting (Dolibarr), write, admins only: record a payment received for a validated invoice (whole remaining amount, or `amount`). The invoice is marked paid when nothing remains. confirmed: true; the chat asks the user to confirm.")]
    async fn compta_add_payment(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<NewPayment>) -> Result<String, String> {
        self.may_write(&parts, a.confirmed, "record a payment")?;
        let date = doli::date_ts(&a.date)?;
        let i = self.invoice(a.invoice_id).await?;
        if invoice_status(&i) != "unpaid" {
            return Err(format!("invoice #{} is {}: payments go on validated, unpaid invoices", a.invoice_id, invoice_status(&i)));
        }
        let common = json!({
            "datepaye": date, "paymentid": a.payment_type_id, "closepaidinvoices": "yes",
            "accountid": a.bank_account_id, "num_payment": a.reference.clone().unwrap_or_default(), "comment": "",
        });
        match a.amount {
            None => {
                self.doli.post(&format!("/invoices/{}/payments", a.invoice_id), common).await?;
            }
            Some(x) if x > 0.0 => {
                let mut body = common;
                body["arrayofamounts"] = json!({ a.invoice_id.to_string(): { "amount": format!("{x:.2}"), "multicurrency_amount": "" } });
                self.doli.post("/invoices/paymentsdistributed", body).await?;
            }
            Some(_) => return Err("amount must be positive".into()),
        }
        let i = self.invoice(a.invoice_id).await?;
        Ok(format!("payment recorded: {}\nremaining to pay: {}", doc_line(&i, invoice_status(&i)), amount(&i, "remaintopay")))
    }
}

#[tool_handler]
impl ServerHandler for Compta {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }
}

#[tokio::main]
pub async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    let listen = std::env::var("LISTEN").unwrap_or_else(|_| "0.0.0.0:8000".into());
    let url = std::env::var("DOLIBARR_URL").unwrap_or_default();
    let doli = Arc::new(Dolibarr::new(&url, &std::env::var("DOLIBARR_API_KEY").unwrap_or_default()));
    if doli.configured() {
        tracing::info!("Dolibarr: {url}");
    } else {
        tracing::warn!("no DOLIBARR_URL or DOLIBARR_API_KEY: the tools answer \"not connected\"");
    }
    let mut config = StreamableHttpServerConfig::default();
    config.allowed_hosts = vec!["mcp-compta".into(), "mcp-compta:8000".into(), "localhost".into(), "127.0.0.1".into()];
    let service = StreamableHttpService::new(move || Ok(Compta::new(doli.clone())), Arc::new(LocalSessionManager::default()), config);
    let app = axum::Router::new()
        .route_service("/mcp", service)
        .layer(middleware::from_fn(auth))
        .route("/health", axum::routing::get(|| async { "ok" }));
    let listener = tokio::net::TcpListener::bind(&listen).await?;
    tracing::info!("mcp-compta listening on http://{listen}");
    axum::serve(listener, app).await?;
    Ok(())
}
