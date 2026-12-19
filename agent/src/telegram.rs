//! Telegram (docs/BACKLOG.md 07): a member talks to the assistant from
//! Telegram, in a private chat with the team's bot, and gets her
//! notifications there. A team's module, off unless wgd gives the bot's
//! token (customer.toml [modules] telegram, `wgd team-secret <id> set
//! telegram`): AGENT_TELEGRAM_TOKEN.
//!
//! - Network: long polling (getUpdates), outgoing only: nothing to open
//!   on the gateway (it signs every request in through wgd-auth), no
//!   public route, no webhook secret; the same locally and on the server.
//!   One agent per bot (Telegram serves getUpdates to one reader).
//! - The token stays here: in the URLs to Telegram only, never logged
//!   (errors without their URL), never in a tool's answer nor in the
//!   model's context. AGENT_TELEGRAM_API: the Bot API (default
//!   https://api.telegram.org; the tests' fake one).
//! - Linking: the member makes a one-time code on her page (« Telegram »
//!   under Notifications: CODE_MINUTES, kept hashed, one per member), then
//!   sends `/start <code>` to the bot (the page's link does it). A
//!   Telegram identity alone never links anything. One Telegram account
//!   per member and one member per account: a new link replaces the old.
//!   Wrong codes: MAX_TRIES per Telegram account per CODE_MINUTES.
//! - Unlinked (never, taken back from the page or with /delier, or the
//!   member left the team): the bot says how to link and nothing else; no
//!   task started, none read.
//! - Linked: private chats only. A message goes to her « Telegram »
//!   conversation (a thread of hers, on the page too) and runs with her
//!   rights, as if she wrote it on the page. The answer comes back as a
//!   link by default; its text only when she chose it on her page
//!   (`full_text`, off by default), never the tools' results. A sensitive
//!   action (the gate) is never answered from Telegram: the bot sends the
//!   link to confirm or refuse it in wagudesk. /taches: her latest tasks
//!   (title, state, link), /nouveau: a new conversation, /delier.
//! - Notifications (notify.rs): as on her devices (push.rs), the title and
//!   the state with a link, never what it came to; `notify` on by default
//!   once linked, off from her page.

use crate::App;
use anyhow::{Context, Result, bail};
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use oi_kit_provider_types::conversation::message::{Message, MessageContentBlock};
use ring::rand::{SecureRandom, SystemRandom};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::Row;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use uuid::Uuid;

pub const SCHEMA: &str = r#"
create table if not exists wgd_agent.telegram_links (
  login text primary key,
  tg_user bigint not null unique,
  tg_name text,
  thread_id uuid references wgd_agent.threads(id) on delete set null,
  notify boolean not null default true,
  full_text boolean not null default false,
  linked_at timestamptz not null default now()
);
create table if not exists wgd_agent.telegram_codes (
  login text primary key,
  code_hash text not null unique,
  expires_at timestamptz not null
);
create table if not exists wgd_agent.telegram_state (
  id int primary key default 1 check (id = 1),
  next_update bigint not null
);
"#;

/// A code lives this long; wrong codes are counted over the same time.
const CODE_MINUTES: i64 = 10;
const CODE_LEN: usize = 12;
/// No 0/O, 1/I/L: read from a screen, typed on a phone.
const CODE_CHARS: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
const MAX_TRIES: u32 = 5;
/// Telegram's limit is 4096 characters; the rest of an answer stays on the page.
const TEXT_MAX: usize = 3500;
/// How long the bot waits for an answer before saying it is still running.
const ANSWER_WAIT: Duration = Duration::from_secs(15 * 60);

pub struct Telegram {
    token: String,
    api: String,
    http: reqwest::Client,
    /// getUpdates' wait (AGENT_TELEGRAM_POLL_S, default 25 s).
    poll: u64,
    /// The chat page's address, for links (AGENT_PUBLIC_URL).
    public_url: String,
    /// The bot's @name (getMe), for the page's link.
    bot: Mutex<Option<String>>,
    /// Wrong codes per Telegram account: (count, since).
    tries: Mutex<HashMap<i64, (u32, Instant)>>,
}

impl Telegram {
    /// AGENT_TELEGRAM_TOKEN (none or empty: no Telegram at all).
    pub fn from_env() -> Option<Arc<Self>> {
        let token = std::env::var("AGENT_TELEGRAM_TOKEN").ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty())?;
        if token.contains(['/', '?', '#', ' ']) {
            tracing::error!("AGENT_TELEGRAM_TOKEN: not a bot token; Telegram off");
            return None;
        }
        let api = std::env::var("AGENT_TELEGRAM_API").ok().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "https://api.telegram.org".into());
        let poll = std::env::var("AGENT_TELEGRAM_POLL_S").ok().and_then(|s| s.parse().ok()).unwrap_or(25u64).clamp(1, 50);
        let http = reqwest::Client::builder().timeout(Duration::from_secs(poll + 15)).redirect(reqwest::redirect::Policy::none()).build().ok()?;
        let public_url = std::env::var("AGENT_PUBLIC_URL").unwrap_or_default().trim().trim_end_matches('/').to_string();
        tracing::info!(api, "Telegram on (long polling)");
        Some(Arc::new(Self { token, api: api.trim_end_matches('/').to_string(), http, poll, public_url, bot: Mutex::new(None), tries: Mutex::default() }))
    }

    /// One Bot API call; its `result`. Errors never carry the URL (it holds the token).
    async fn call(&self, method: &str, body: Value) -> Result<Value> {
        let url = format!("{}/bot{}/{method}", self.api, self.token);
        let r = self.http.post(url).json(&body).send().await.map_err(|e| anyhow::anyhow!("{method}: {}", e.without_url()))?;
        let status = r.status();
        let v: Value = r.json().await.map_err(|e| anyhow::anyhow!("{method}: {}", e.without_url()))?;
        if !status.is_success() || v["ok"] != true {
            bail!("{method}: {status} {}", v["description"].as_str().unwrap_or(""));
        }
        Ok(v["result"].clone())
    }

    /// A plain text message (no markup: nothing to escape), links not previewed.
    pub async fn say(&self, chat: i64, text: &str) {
        let body = json!({ "chat_id": chat, "text": text, "link_preview_options": { "is_disabled": true } });
        if let Err(e) = self.call("sendMessage", body).await {
            tracing::warn!("telegram: {e:#}");
        }
    }

    fn link(&self, thread: Uuid) -> String {
        if self.public_url.is_empty() { "dans WaguDesk".into() } else { format!("{}/t/{thread}", self.public_url) }
    }

    fn page(&self) -> String {
        if self.public_url.is_empty() { "la page WaguDesk".into() } else { self.public_url.clone() }
    }

    fn bot_name(&self) -> Option<String> {
        self.bot.lock().unwrap().clone()
    }

    /// A wrong code from `user`: false when they are over MAX_TRIES.
    fn try_code(&self, user: i64, wrong: bool) -> bool {
        let mut t = self.tries.lock().unwrap();
        t.retain(|_, (_, since)| since.elapsed() < Duration::from_secs(CODE_MINUTES as u64 * 60));
        let e = t.entry(user).or_insert((0, Instant::now()));
        if wrong {
            e.0 += 1;
        }
        e.0 < MAX_TRIES
    }
}

/// The module when it is on.
fn on(app: &App) -> Option<&Arc<Telegram>> {
    app.telegram.as_ref()
}

fn hash(code: &str) -> String {
    let d = ring::digest::digest(&ring::digest::SHA256, code.as_bytes());
    d.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

fn new_code() -> Result<String> {
    let mut b = [0u8; CODE_LEN];
    SystemRandom::new().fill(&mut b).map_err(|_| anyhow::anyhow!("no randomness"))?;
    // 256 % 31 leaves a small bias: still about 59 bits a code.
    Ok(b.iter().map(|x| CODE_CHARS[*x as usize % CODE_CHARS.len()] as char).collect())
}

/// A code as typed: spaces and dashes out, upper case.
fn normalize(code: &str) -> String {
    code.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_uppercase()).collect()
}

/// What a state is called, as push.rs says it.
fn state_fr(status: &str) -> &str {
    match status {
        "done" => "Finie",
        "failed" => "Échec",
        "waiting" => "Attend votre confirmation",
        "interrupted" => "Interrompue",
        "running" => "En cours",
        "cancelled" => "Arrêtée",
        "shared" => "Partagée avec vous",
        "follow" => "Vous en avez le suivi",
        "share_admin" => "Partage géré par une admin",
        s => s,
    }
}

// ---- The loop ---------------------------------------------------------------

/// Long polling, for good (spawned at start when the module is on).
pub fn spawn(app: Arc<App>) {
    let Some(tg) = on(&app).cloned() else { return };
    tokio::spawn(async move {
        let mut backoff = 1u64;
        // The bot's name, for the page's link (again until Telegram answers).
        while tg.bot_name().is_none() {
            match tg.call("getMe", json!({})).await {
                Ok(me) => *tg.bot.lock().unwrap() = me["username"].as_str().map(str::to_string),
                Err(e) => {
                    tracing::warn!("telegram: {e:#}");
                    tokio::time::sleep(Duration::from_secs(backoff)).await;
                    backoff = (backoff * 2).min(60);
                }
            }
        }
        tracing::info!(bot = tg.bot_name(), "telegram: bot ready");
        let mut next: i64 = sqlx::query_scalar("select next_update from wgd_agent.telegram_state where id = 1").fetch_optional(app.db.pool()).await.ok().flatten().unwrap_or(0);
        backoff = 1;
        loop {
            let r = tg.call("getUpdates", json!({ "offset": next, "timeout": tg.poll, "allowed_updates": ["message"] })).await;
            let updates = match r {
                Ok(Value::Array(u)) => u,
                Ok(_) => vec![],
                Err(e) => {
                    // 409: another reader of this bot (a webhook, another agent).
                    tracing::warn!("telegram: {e:#}");
                    tokio::time::sleep(Duration::from_secs(backoff)).await;
                    backoff = (backoff * 2).min(60);
                    continue;
                }
            };
            backoff = 1;
            for u in updates {
                let Some(id) = u["update_id"].as_i64() else { continue };
                next = next.max(id + 1);
                if let Some(m) = u.get("message").cloned() {
                    tokio::spawn(handle(app.clone(), tg.clone(), m));
                }
            }
            // Read before handled: an update is never run twice after a restart.
            let _ = sqlx::query("insert into wgd_agent.telegram_state (id, next_update) values (1, $1) on conflict (id) do update set next_update = excluded.next_update")
                .bind(next)
                .execute(app.db.pool())
                .await;
        }
    });
}

/// A linked member: her login, her Telegram conversation, her choices.
struct Link {
    login: String,
    thread: Option<Uuid>,
    full_text: bool,
}

/// The link of Telegram account `user`, if its member is still in the team.
async fn link_of(app: &App, user: i64) -> Result<Option<Link>> {
    let Some(r) = sqlx::query("select login, thread_id, full_text from wgd_agent.telegram_links where tg_user = $1").bind(user).fetch_optional(app.db.pool()).await? else { return Ok(None) };
    let login: String = r.get("login");
    if !app.members.get().iter().any(|m| m.login == login) {
        // Left the team: the link goes with her.
        sqlx::query("delete from wgd_agent.telegram_links where login = $1").bind(&login).execute(app.db.pool()).await?;
        tracing::info!(login, "telegram: link of a departed member removed");
        return Ok(None);
    }
    Ok(Some(Link { login, thread: r.get("thread_id"), full_text: r.get("full_text") }))
}

const HELP: &str = "Écrivez votre demande : je la traite avec vos accès, dans votre conversation « Telegram » de WaguDesk.\n\n/taches : vos dernières tâches\n/nouveau : une nouvelle conversation\n/delier : délier ce compte Telegram\n\nUne action à confirmer se confirme toujours dans WaguDesk.";

/// One message from Telegram.
async fn handle(app: Arc<App>, tg: Arc<Telegram>, m: Value) {
    let chat = m["chat"]["id"].as_i64();
    let user = m["from"]["id"].as_i64();
    let (Some(chat), Some(user)) = (chat, user) else { return };
    // Private chats only: a group would show the answers to everyone in it.
    if m["chat"]["type"] != "private" || chat != user || m["from"]["is_bot"] == true {
        tracing::info!("telegram: a message outside a private chat, ignored");
        return;
    }
    let text = m["text"].as_str().unwrap_or("").trim().to_string();
    let (cmd, arg) = match text.strip_prefix('/') {
        Some(rest) => {
            let (c, a) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            // /cmd@bot_name in a client that adds it.
            (c.split('@').next().unwrap_or("").to_lowercase(), a.trim().to_string())
        }
        None => (String::new(), String::new()),
    };
    if (cmd == "start" || cmd == "lier") && !arg.is_empty() {
        let name = [m["from"]["first_name"].as_str(), m["from"]["last_name"].as_str()].into_iter().flatten().collect::<Vec<_>>().join(" ");
        let name = match m["from"]["username"].as_str() {
            Some(u) => format!("{name} (@{u})").trim().to_string(),
            None => name,
        };
        let reply = match link(&app, &tg, user, &arg, &name).await {
            Ok(r) => r,
            Err(e) => {
                tracing::error!("telegram link: {e:#}");
                "Erreur interne : réessayez plus tard.".into()
            }
        };
        return tg.say(chat, &reply).await;
    }
    let l = match link_of(&app, user).await {
        Ok(Some(l)) => l,
        Ok(None) => {
            let how = format!(
                "Ce compte Telegram n'est lié à aucun membre de l'équipe : je ne peux rien faire pour lui.\n\nPour le lier : dans WaguDesk ({}), Activité → Notifications → Telegram, « Lier un compte », puis envoyez-moi /start suivi du code.",
                tg.page()
            );
            return tg.say(chat, &how).await;
        }
        Err(e) => {
            tracing::error!("telegram: {e:#}");
            return tg.say(chat, "Erreur interne : réessayez plus tard.").await;
        }
    };
    let reply = match cmd.as_str() {
        "" if text.is_empty() => Ok(Some("Je ne lis que le texte pour l'instant.".to_string())),
        "" => ask(&app, &tg, chat, &l, &text).await,
        "taches" | "tâches" | "tasks" => tasks(&app, &tg, &l.login).await.map(Some),
        "nouveau" | "new" => sqlx::query("update wgd_agent.telegram_links set thread_id = null where login = $1")
            .bind(&l.login)
            .execute(app.db.pool())
            .await
            .map(|_| Some("C'est noté : votre prochain message ouvre une nouvelle conversation.".to_string()))
            .map_err(Into::into),
        "delier" | "délier" | "unlink" => unlink(&app, &l.login, "telegram").await.map(|_| Some("Ce compte Telegram n'est plus lié à WaguDesk.".to_string())),
        _ => Ok(Some(HELP.to_string())),
    };
    match reply {
        Ok(Some(r)) => tg.say(chat, &r).await,
        Ok(None) => {}
        Err(e) => {
            tracing::error!(login = l.login, "telegram: {e:#}");
            tg.say(chat, "Erreur interne : réessayez plus tard.").await
        }
    }
}

/// `/start <code>`: the code made on the member's page links this account.
async fn link(app: &App, tg: &Telegram, user: i64, code: &str, name: &str) -> Result<String> {
    if !tg.try_code(user, false) {
        return Ok(format!("Trop d'essais : attendez {CODE_MINUTES} minutes, puis demandez un nouveau code sur la page."));
    }
    let code = normalize(code);
    let login: Option<String> = if code.len() == CODE_LEN {
        sqlx::query_scalar("delete from wgd_agent.telegram_codes where code_hash = $1 and expires_at > now() returning login").bind(hash(&code)).fetch_optional(app.db.pool()).await?
    } else {
        None
    };
    let member = login.as_deref().and_then(|l| app.members.get().iter().find(|m| m.login == l).cloned());
    let Some(member) = member else {
        tg.try_code(user, true);
        tracing::warn!("telegram: a wrong or expired code");
        return Ok("Ce code n'est pas valable (faux, déjà utilisé ou expiré). Demandez-en un nouveau sur la page WaguDesk.".into());
    };
    let mut tx = app.db.pool().begin().await?;
    // One account per member, one member per account: the old links go.
    sqlx::query("delete from wgd_agent.telegram_links where login = $1 or tg_user = $2").bind(&member.login).bind(user).execute(&mut *tx).await?;
    sqlx::query("insert into wgd_agent.telegram_links (login, tg_user, tg_name) values ($1, $2, $3)").bind(&member.login).bind(user).bind(name.chars().take(120).collect::<String>()).execute(&mut *tx).await?;
    tx.commit().await?;
    tracing::info!(login = member.login, "telegram: account linked");
    app.tasks.send_to(&member.login, "telegram", json!({ "linked": true }));
    let who = if member.name.is_empty() { member.login.clone() } else { member.name.clone() };
    Ok(format!("Compte lié à {who}. {HELP}"))
}

/// The link taken back (`by`: page, telegram).
async fn unlink(app: &App, login: &str, by: &str) -> Result<Option<i64>> {
    let user: Option<i64> = sqlx::query_scalar("delete from wgd_agent.telegram_links where login = $1 returning tg_user").bind(login).fetch_optional(app.db.pool()).await?;
    sqlx::query("delete from wgd_agent.telegram_codes where login = $1").bind(login).execute(app.db.pool()).await?;
    if user.is_some() {
        tracing::info!(login, by, "telegram: account unlinked");
        app.tasks.send_to(login, "telegram", json!({ "linked": false }));
    }
    Ok(user)
}

/// /taches: the member's latest tasks, their state and link (never what they came to).
async fn tasks(app: &App, tg: &Telegram, login: &str) -> Result<String> {
    let list: Vec<_> = app.db.threads(login).await?.into_iter().filter(|t| t.status.is_some()).take(6).collect();
    if list.is_empty() {
        return Ok("Aucune tâche pour l'instant.".into());
    }
    let mut out = String::from("Vos dernières tâches :");
    for t in list {
        let running = app.live.lock().unwrap().get(&t.id).is_some_and(|l| l.running.load(Ordering::SeqCst));
        let status = if running { "running" } else { t.status.as_deref().unwrap_or("") };
        let title: String = t.title.as_deref().unwrap_or("Sans titre").trim_start_matches("↳ ").chars().take(80).collect();
        out.push_str(&format!("\n\n• {} : {title}\n{}", state_fr(status), tg.link(t.id)));
    }
    Ok(out)
}

/// The text of the assistant's last answer (what the member sees, no tool result).
fn last_answer(c: &oi_kit_provider_types::conversation::Conversation) -> String {
    c.messages()
        .iter()
        .rev()
        .find(|m| m.role == rmcp::model::Role::Assistant && m.metadata.user_visible && m.content.iter().any(|b| matches!(b, MessageContentBlock::Text(t) if !t.text.trim().is_empty())))
        .map(|m| {
            m.content
                .iter()
                .filter_map(|b| match b {
                    MessageContentBlock::Text(t) => Some(t.text.trim()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n\n")
        })
        .unwrap_or_default()
}

/// A message to the assistant, in the member's Telegram conversation, with
/// her rights; the answer (a link, or its text if she chose it) when the
/// run ends. None: already answered.
async fn ask(app: &Arc<App>, tg: &Telegram, chat: i64, l: &Link, text: &str) -> Result<Option<String>> {
    if text.chars().count() > 4096 {
        return Ok(Some("Message trop long.".into()));
    }
    // Her conversation: still there and hers, else a new one.
    let thread = match l.thread {
        Some(t) if app.db.thread(t, &l.login).await?.is_some() => t,
        _ => {
            let t = Uuid::new_v4();
            if app.db.create_thread(t, &l.login).await?.is_none() {
                bail!("thread {t} not created");
            }
            sqlx::query("update wgd_agent.telegram_links set thread_id = $2 where login = $1").bind(&l.login).bind(t).execute(app.db.pool()).await?;
            t
        }
    };
    let link = tg.link(thread);
    // A confirmation waiting: answered in wagudesk only, never by writing here.
    if !crate::view::pending_gates(&app.db.conversation(thread).await?).is_empty() {
        return Ok(Some(format!("Une action attend votre confirmation dans WaguDesk. Confirmez-la ou refusez-la là-bas, puis écrivez-moi à nouveau :\n{link}")));
    }
    let live = app.live(thread);
    let queue = live.steer.lock().await;
    if live.running.load(Ordering::SeqCst) {
        return Ok(Some(format!("Une réponse est déjà en cours dans cette conversation : attendez qu'elle finisse.\n{link}")));
    }
    let Some(cancel) = live.start_as(&l.login) else { return Ok(Some("Une réponse est déjà en cours : attendez qu'elle finisse.".into())) };
    drop(queue);
    // Listened to before it starts: its end is not missed.
    let mut rx = live.tx.subscribe();
    let client = Uuid::new_v4();
    let message = Message::user().with_text(text).with_id(client.to_string());
    match app.db.add_user_message(thread, client, &message, text, Some(&l.login)).await {
        Ok(true) => {}
        other => {
            live.running.store(false, Ordering::SeqCst);
            other.context("the message")?;
            bail!("the message was not saved");
        }
    }
    if let Some(mut v) = crate::view::message(&message) {
        v["author"] = json!(l.login);
        live.send("message", v);
    }
    tracing::info!(%thread, login = l.login, "telegram: run");
    tokio::spawn(crate::run::run(app.clone(), thread, l.login.clone(), live.clone(), cancel));
    let _ = tg.call("sendChatAction", json!({ "chat_id": chat, "action": "typing" })).await;
    let end = tokio::time::timeout(ANSWER_WAIT, async {
        loop {
            match rx.recv().await {
                Ok(("run", d)) if d["status"] != "running" => return d["status"].as_str().unwrap_or("").to_string(),
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(_) => return String::new(),
            }
        }
    })
    .await;
    drop(rx);
    Ok(Some(match end.as_deref() {
        Ok("done") => {
            let answer = if l.full_text { last_answer(&app.db.conversation(thread).await?) } else { String::new() };
            if answer.is_empty() {
                format!("Réponse prête :\n{link}")
            } else if answer.chars().count() > TEXT_MAX {
                format!("{}…\n\nLa suite dans WaguDesk :\n{link}", answer.chars().take(TEXT_MAX).collect::<String>())
            } else {
                answer
            }
        }
        Ok("waiting") => format!("Une action demande votre confirmation. Pour votre sécurité, elle se confirme ou se refuse dans WaguDesk, pas ici :\n{link}"),
        Ok("failed") => format!("La réponse a échoué.\n{link}"),
        Ok("cancelled") => "Réponse arrêtée.".to_string(),
        Ok(_) => format!("La réponse s'est interrompue.\n{link}"),
        Err(_) => format!("La réponse prend du temps : la notification suivra.\n{link}"),
    }))
}

// ---- Notifications (notify.rs) ---------------------------------------------

/// A notification of `login`'s on her Telegram too (if linked, `notify`
/// on): the title and the state with a link, never the outcome; in the background.
pub fn notify(app: &Arc<App>, login: &str, status: &str, title: Option<&str>, thread: Uuid) {
    let Some(tg) = on(app).cloned() else { return };
    let (app, login, status, title) = (app.clone(), login.to_string(), status.to_string(), title.map(str::to_string));
    tokio::spawn(async move {
        if !app.members.get().iter().any(|m| m.login == login) {
            return;
        }
        let r = sqlx::query_scalar::<_, i64>("select tg_user from wgd_agent.telegram_links where login = $1 and notify").bind(&login).fetch_optional(app.db.pool()).await;
        let chat = match r {
            Ok(Some(c)) => c,
            Ok(None) => return,
            Err(e) => return tracing::warn!(login, "telegram notification: {e:#}"),
        };
        let title: String = title.as_deref().unwrap_or("Tâche").trim_start_matches("↳ ").chars().take(120).collect();
        tg.say(chat, &format!("{} : {title}\n{}", state_fr(&status), tg.link(thread))).await;
    });
}

// ---- The page (Activité → Notifications → Telegram) -------------------------

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/api/v1/telegram", get(info).put(settings).delete(remove))
        .route("/api/v1/telegram/code", post(code))
        .with_state(app)
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "error": msg }))).into_response()
}

fn internal(e: impl std::fmt::Display) -> Response {
    tracing::error!("telegram: {e}");
    err(StatusCode::INTERNAL_SERVER_ERROR, "erreur interne")
}

const OFF: &str = "Telegram n'est pas activé pour l'équipe";

/// GET /api/v1/telegram: on for the team or not, the bot, her link.
async fn info(State(app): State<Arc<App>>, h: HeaderMap) -> Response {
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let Some(tg) = on(&app) else { return Json(json!({ "on": false })).into_response() };
    let r = sqlx::query("select tg_name, linked_at, notify, full_text from wgd_agent.telegram_links where login = $1").bind(&m.login).fetch_optional(app.db.pool()).await;
    let linked = match r {
        Ok(Some(r)) => json!({ "name": r.get::<Option<String>, _>("tg_name"), "since": r.get::<chrono::DateTime<chrono::Utc>, _>("linked_at"), "notify": r.get::<bool, _>("notify"), "text": r.get::<bool, _>("full_text") }),
        Ok(None) => Value::Null,
        Err(e) => return internal(e),
    };
    Json(json!({ "on": true, "bot": tg.bot_name(), "linked": linked })).into_response()
}

/// POST /api/v1/telegram/code: a new one-time code (the previous one gone).
async fn code(State(app): State<Arc<App>>, h: HeaderMap) -> Response {
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let Some(tg) = on(&app) else { return err(StatusCode::NOT_FOUND, OFF) };
    let code = match new_code() {
        Ok(c) => c,
        Err(e) => return internal(e),
    };
    let r = sqlx::query(
        "insert into wgd_agent.telegram_codes (login, code_hash, expires_at) values ($1, $2, now() + make_interval(mins => $3))
         on conflict (login) do update set code_hash = excluded.code_hash, expires_at = excluded.expires_at returning expires_at",
    )
    .bind(&m.login)
    .bind(hash(&code))
    .bind(CODE_MINUTES as i32)
    .fetch_one(app.db.pool())
    .await;
    let expires: chrono::DateTime<chrono::Utc> = match r {
        Ok(r) => r.get("expires_at"),
        Err(e) => return internal(e),
    };
    tracing::info!(login = m.login, "telegram: link code made");
    let bot = tg.bot_name();
    let url = bot.as_ref().map(|b| format!("https://t.me/{b}?start={code}"));
    Json(json!({ "code": code, "bot": bot, "url": url, "expires_at": expires, "minutes": CODE_MINUTES })).into_response()
}

#[derive(Deserialize)]
struct Settings {
    notify: Option<bool>,
    text: Option<bool>,
}

/// PUT /api/v1/telegram {notify?, text?}: what her Telegram gets.
async fn settings(State(app): State<Arc<App>>, h: HeaderMap, Json(s): Json<Settings>) -> Response {
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    if on(&app).is_none() {
        return err(StatusCode::NOT_FOUND, OFF);
    }
    let r = sqlx::query("update wgd_agent.telegram_links set notify = coalesce($2, notify), full_text = coalesce($3, full_text) where login = $1")
        .bind(&m.login)
        .bind(s.notify)
        .bind(s.text)
        .execute(app.db.pool())
        .await;
    match r {
        Ok(r) if r.rows_affected() == 0 => err(StatusCode::CONFLICT, "aucun compte Telegram lié"),
        Ok(_) => {
            tracing::info!(login = m.login, notify = ?s.notify, text = ?s.text, "telegram: settings");
            info(State(app), h).await
        }
        Err(e) => internal(e),
    }
}

/// DELETE /api/v1/telegram: her link taken back (and a code not used yet).
async fn remove(State(app): State<Arc<App>>, h: HeaderMap) -> Response {
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let Some(tg) = on(&app).cloned() else { return err(StatusCode::NOT_FOUND, OFF) };
    match unlink(&app, &m.login, "page").await {
        Ok(user) => {
            if let Some(chat) = user {
                tokio::spawn(async move { tg.say(chat, "Ce compte Telegram n'est plus lié à WaguDesk : je ne peux plus rien faire pour lui.").await });
            }
            Json(json!({ "removed": user.is_some() })).into_response()
        }
        Err(e) => internal(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes() {
        let c = new_code().unwrap();
        assert_eq!(c.len(), CODE_LEN);
        assert!(c.bytes().all(|b| CODE_CHARS.contains(&b)));
        assert_ne!(c, new_code().unwrap());
        assert_eq!(normalize(" abcd-efgh 2345 "), "ABCDEFGH2345");
        assert_eq!(hash("ABC").len(), 64);
        assert_ne!(hash("ABC"), hash("ABD"));
    }

    #[test]
    fn states_as_push_says_them() {
        assert_eq!(state_fr("waiting"), "Attend votre confirmation");
        assert_eq!(state_fr("done"), "Finie");
    }
}
