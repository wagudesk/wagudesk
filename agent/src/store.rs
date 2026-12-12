//! Postgres (the stack's, schema wgd_agent): threads, messages as oi-kit
//! produced them (JSON, in order; a conversation is their replay), usage,
//! files the assistant hands the user (vm_get: deleted with their thread),
//! runs (tasks.rs: one row per run of a thread; the thread keeps the task's
//! kind, last status and summary).
//!
//! Past tasks (task_history, builtin.rs; docs/MEMORY.md §4, M4, M5): a
//! French full-text index on each thread's title and summary, accents
//! folded by `wgd_agent.fold` (no unaccent extension: it is not immutable
//! and not always there), lexical only.
//!
//! Messages (search.rs, docs/BACKLOG.md 08): the same on each message's
//! visible text, a stored column `doc` (generated) with its GIN index.

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use oi_kit_provider_types::conversation::{Conversation, message::Message, token_usage::ProviderUsage};
use serde::Serialize;
use sqlx::{PgPool, Row, postgres::PgPoolOptions};
use uuid::Uuid;

pub struct Db(PgPool);

#[derive(Serialize, Clone)]
pub struct Thread {
    pub id: Uuid,
    pub title: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// The task: chat (for now; background, sub, scheduled later), its
    /// last run's status (none: never ran), what it came to.
    pub kind: String,
    pub status: Option<String>,
    pub summary: Option<String>,
    /// A sub-agent's: the thread that started it (subtasks.rs).
    pub parent: Option<Uuid>,
}

const SCHEMA: &str = r#"
create schema if not exists wgd_agent;
create table if not exists wgd_agent.threads (
  id uuid primary key,
  owner text not null,
  title text,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create index if not exists threads_owner on wgd_agent.threads (owner, updated_at desc);
create table if not exists wgd_agent.messages (
  seq bigserial primary key,
  thread_id uuid not null references wgd_agent.threads(id) on delete cascade,
  client_id uuid,
  body jsonb not null,
  created_at timestamptz not null default now()
);
create index if not exists messages_thread on wgd_agent.messages (thread_id, seq);
create unique index if not exists messages_client on wgd_agent.messages (thread_id, client_id) where client_id is not null;
create table if not exists wgd_agent.usage (
  id bigserial primary key,
  thread_id uuid references wgd_agent.threads(id) on delete set null,
  owner text not null,
  body jsonb not null,
  created_at timestamptz not null default now()
);
create table if not exists wgd_agent.files (
  id uuid primary key,
  thread_id uuid not null references wgd_agent.threads(id) on delete cascade,
  owner text not null,
  name text not null,
  size bigint not null,
  data bytea not null,
  created_at timestamptz not null default now()
);
create index if not exists files_thread on wgd_agent.files (thread_id);
alter table wgd_agent.threads add column if not exists kind text not null default 'chat';
alter table wgd_agent.threads add column if not exists status text;
alter table wgd_agent.threads add column if not exists summary text;
alter table wgd_agent.threads add column if not exists max_turns int;
-- Sub-agents (subtasks.rs): the thread that started it, the tools it was
-- narrowed to (none: all a sub-agent may have).
alter table wgd_agent.threads add column if not exists parent uuid references wgd_agent.threads(id) on delete set null;
alter table wgd_agent.threads add column if not exists tools text[];
create index if not exists threads_parent on wgd_agent.threads (parent) where parent is not null;
-- When its parent last read its final answer (task_wait, task_status):
-- not read, the parent goes on by itself once they have all ended.
alter table wgd_agent.threads add column if not exists reported_at timestamptz;
create table if not exists wgd_agent.runs (
  id uuid primary key,
  thread_id uuid not null references wgd_agent.threads(id) on delete cascade,
  owner text not null,
  trigger text not null,
  status text not null,
  reason text,
  started_at timestamptz not null default now(),
  ended_at timestamptz,
  calls int not null default 0,
  input_tokens bigint not null default 0,
  output_tokens bigint not null default 0,
  cost double precision not null default 0
);
create index if not exists runs_thread on wgd_agent.runs (thread_id, started_at desc);
create index if not exists runs_open on wgd_agent.runs (status) where status in ('queued', 'running');
-- Scheduled tasks (schedule.rs): one start per (task, minute); a
-- departed member's threads, deleted after AGENT_DEPARTED_DAYS.
create table if not exists wgd_agent.schedule_runs (
  task text not null,
  due text not null,
  owner text not null,
  trigger text not null,
  thread_id uuid references wgd_agent.threads(id) on delete set null,
  created_at timestamptz not null default now(),
  primary key (task, due)
);
create index if not exists schedule_runs_last on wgd_agent.schedule_runs (task, created_at desc);
create table if not exists wgd_agent.departed (
  login text primary key,
  since timestamptz not null default now()
);
-- Notifications (notify.rs): one per (run, status), the owner's.
create table if not exists wgd_agent.notifications (
  id uuid primary key,
  login text not null,
  thread_id uuid not null references wgd_agent.threads(id) on delete cascade,
  run_id uuid not null,
  status text not null,
  kind text not null,
  title text,
  summary text,
  created_at timestamptz not null default now(),
  read_at timestamptz,
  unique (run_id, status)
);
create index if not exists notifications_login on wgd_agent.notifications (login, created_at desc);
-- Skill suggestions (suggest.rs, docs/BACKLOG.md 03): what the assistant
-- proposed, until its owner decides on the card (open, saved, proposed,
-- ignored); `base`: the skill it updates, as it was then.
create table if not exists wgd_agent.skill_suggestions (
  id uuid primary key,
  login text not null,
  thread_id uuid not null references wgd_agent.threads(id) on delete cascade,
  name text not null,
  path text not null,
  update_of text,
  base text,
  content text not null,
  status text not null default 'open',
  scope text,
  result text,
  created_at timestamptz not null default now(),
  decided_at timestamptz
);
create index if not exists skill_suggestions_login on wgd_agent.skill_suggestions (login, path);
-- Business events (dunning.rs, docs/BACKLOG.md 04): the thread of a pass
-- (not resumed after a restart), and one row per (invoice, reminder):
-- preparing, drafted, settled (paid or cancelled before the draft),
-- uncertain (the draft may or may not exist: never retried).
alter table wgd_agent.threads add column if not exists event text;
create table if not exists wgd_agent.reminders (
  invoice_id bigint not null,
  reminder int not null,
  invoice_ref text not null,
  status text not null,
  task text not null,
  thread_id uuid references wgd_agent.threads(id) on delete set null,
  mailbox text,
  recipient text,
  detail text,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now(),
  primary key (invoice_id, reminder)
);
-- Lowercase without accents: translated before lower(), which knows only
-- ASCII under a C locale (both lists the same length, or translate drops).
create or replace function wgd_agent.fold(t text) returns text language sql immutable parallel safe as $f$
  select lower(translate(replace(replace(replace(replace(coalesce(t, ''), 'œ', 'oe'), 'Œ', 'oe'), 'æ', 'ae'), 'Æ', 'ae'),
    'àáâãäåçèéêëìíîïñòóôõöøùúûüýÿÀÁÂÃÄÅÇÈÉÊËÌÍÎÏÑÒÓÔÕÖØÙÚÛÜÝŸ’',
    'aaaaaaceeeeiiiinoooooouuuuyyaaaaaaceeeeiiiinoooooouuuuyy'''))
$f$;
create or replace function wgd_agent.thread_doc(title text, summary text) returns tsvector language sql immutable parallel safe as $f$
  select to_tsvector('french'::regconfig, wgd_agent.fold(coalesce(title, '') || ' ' || coalesce(summary, '')))
$f$;
create index if not exists threads_fts on wgd_agent.threads using gin (wgd_agent.thread_doc(title, summary));
-- Messages' full text (search.rs, docs/BACKLOG.md 08): what the person
-- sees of a message, the user's and the assistant's text blocks of a
-- visible one (no tool calls or results, no thinking), in order; French,
-- accents folded, stored and GIN-indexed (gone with its thread).
create or replace function wgd_agent.message_text(body jsonb) returns text language sql immutable parallel safe as $f$
  select case when body->>'role' in ('user', 'assistant') and coalesce(body->'metadata'->>'userVisible', 'true') = 'true' and jsonb_typeof(body->'content') = 'array'
    then coalesce((select string_agg(c.v->>'text', E'\n' order by c.n) from jsonb_array_elements(body->'content') with ordinality as c(v, n) where c.v->>'type' = 'text'), '')
    else '' end
$f$;
create or replace function wgd_agent.message_doc(body jsonb) returns tsvector language sql immutable parallel safe as $f$
  select to_tsvector('french'::regconfig, wgd_agent.fold(left(wgd_agent.message_text(body), 100000)))
$f$;
alter table wgd_agent.messages add column if not exists doc tsvector generated always as (wgd_agent.message_doc(body)) stored;
create index if not exists messages_fts on wgd_agent.messages using gin (doc);
"#;

const THREAD_COLS: &str = "id, title, created_at, updated_at, kind, status, summary, parent";

/// task_history's filters (`query`: websearch syntax, words, "phrase", -word).
pub struct HistoryQuery {
    pub query: Option<String>,
    pub kind: Option<String>,
    pub since: Option<DateTime<Utc>>,
    /// The calling thread, left out.
    pub exclude: Option<Uuid>,
    pub limit: i64,
}

/// One run of a thread: started, trigger, status, why it stopped.
pub type RunLine = (DateTime<Utc>, String, String, Option<String>);

fn thread(r: &sqlx::postgres::PgRow) -> Thread {
    Thread { id: r.get("id"), title: r.get("title"), created_at: r.get("created_at"), updated_at: r.get("updated_at"), kind: r.get("kind"), status: r.get("status"), summary: r.get("summary"), parent: r.get("parent") }
}

impl Db {
    pub fn pool(&self) -> &PgPool {
        &self.0
    }

    pub async fn connect(url: &str) -> Result<Self> {
        let pool = PgPoolOptions::new().max_connections(8).connect(url).await.context("Postgres")?;
        sqlx::raw_sql(SCHEMA).execute(&pool).await.context("schema")?;
        sqlx::raw_sql(crate::push::SCHEMA).execute(&pool).await.context("push schema")?;
        sqlx::raw_sql(crate::journal::SCHEMA).execute(&pool).await.context("journal schema")?;
        Ok(Self(pool))
    }

    pub async fn threads(&self, owner: &str) -> Result<Vec<Thread>> {
        let rows = sqlx::query(&format!("select {THREAD_COLS} from wgd_agent.threads where owner = $1 order by updated_at desc limit 200"))
            .bind(owner)
            .fetch_all(&self.0)
            .await?;
        Ok(rows.iter().map(thread).collect())
    }

    /// The member's own threads (docs/MEMORY.md M4), best match first with
    /// a query, else newest first. The runs of a team's scheduled task
    /// (its owner and the admins, M4) wait for scheduled tasks
    /// (BACKGROUND.md lot 3): then a column naming the task (e.g.
    /// `threads.task`, its file) and `or (<team task> and <admin>)` here.
    pub async fn history(&self, owner: &str, q: &HistoryQuery) -> Result<Vec<Thread>> {
        let cols = THREAD_COLS.split(", ").map(|c| format!("t.{c}")).collect::<Vec<_>>().join(", ");
        let rows = sqlx::query(&format!(
            "select {cols} from wgd_agent.threads t
             where t.owner = $1
               and ($2::text is null or wgd_agent.thread_doc(t.title, t.summary) @@ websearch_to_tsquery('french', wgd_agent.fold($2)))
               and ($3::text is null or t.kind = $3)
               and ($4::timestamptz is null or t.updated_at >= $4)
               and ($5::uuid is null or t.id <> $5)
             order by case when $2::text is null then 0 else ts_rank(wgd_agent.thread_doc(t.title, t.summary), websearch_to_tsquery('french', wgd_agent.fold($2))) end desc, t.updated_at desc
             limit $6"
        ))
        .bind(owner)
        .bind(&q.query)
        .bind(&q.kind)
        .bind(q.since)
        .bind(q.exclude)
        .bind(q.limit)
        .fetch_all(&self.0)
        .await?;
        Ok(rows.iter().map(thread).collect())
    }

    /// A thread's last runs, newest first (the caller checked its owner).
    pub async fn runs_of(&self, thread: Uuid, n: i64) -> Result<Vec<RunLine>> {
        let rows = sqlx::query("select started_at, trigger, status, reason from wgd_agent.runs where thread_id = $1 order by started_at desc limit $2")
            .bind(thread)
            .bind(n)
            .fetch_all(&self.0)
            .await?;
        Ok(rows.iter().map(|r| (r.get("started_at"), r.get("trigger"), r.get("status"), r.get("reason"))).collect())
    }

    /// A team task's run (schedule.rs: a `team:` definition), whoever it
    /// runs as, with its owner: an admin reads it (not writes).
    pub async fn team_task_thread(&self, id: Uuid) -> Result<Option<(Thread, String)>> {
        let r = sqlx::query(&format!(
            "select {THREAD_COLS}, owner from wgd_agent.threads t where id = $1 and exists (select 1 from wgd_agent.schedule_runs s where s.thread_id = t.id and s.task like 'team:%')"
        ))
        .bind(id)
        .fetch_optional(&self.0)
        .await?;
        Ok(r.as_ref().map(|r| (thread(r), r.get("owner"))))
    }

    /// The thread if `owner` has it (someone else's is "not found").
    pub async fn thread(&self, id: Uuid, owner: &str) -> Result<Option<Thread>> {
        let r = sqlx::query(&format!("select {THREAD_COLS} from wgd_agent.threads where id = $1 and owner = $2"))
            .bind(id)
            .bind(owner)
            .fetch_optional(&self.0)
            .await?;
        Ok(r.as_ref().map(thread))
    }

    /// Which of `ids` are `owner`'s threads (the memory page links only those).
    pub async fn owned_threads(&self, owner: &str, ids: &[Uuid]) -> Result<std::collections::HashSet<Uuid>> {
        if ids.is_empty() {
            return Ok(Default::default());
        }
        let rows = sqlx::query("select id from wgd_agent.threads where owner = $1 and id = any($2)").bind(owner).bind(ids).fetch_all(&self.0).await?;
        Ok(rows.iter().map(|r| r.get("id")).collect())
    }

    /// Creates `id` for `owner` (nothing if it exists); None if it is someone else's.
    pub async fn create_thread(&self, id: Uuid, owner: &str) -> Result<Option<Thread>> {
        sqlx::query("insert into wgd_agent.threads (id, owner) values ($1, $2) on conflict (id) do nothing")
            .bind(id)
            .bind(owner)
            .execute(&self.0)
            .await?;
        self.thread(id, owner).await
    }

    pub async fn delete_thread(&self, id: Uuid, owner: &str) -> Result<bool> {
        let r = sqlx::query("delete from wgd_agent.threads where id = $1 and owner = $2").bind(id).bind(owner).execute(&self.0).await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn conversation(&self, thread: Uuid) -> Result<Conversation> {
        let rows = sqlx::query("select body from wgd_agent.messages where thread_id = $1 order by seq").bind(thread).fetch_all(&self.0).await?;
        let mut c = Conversation::empty();
        for r in rows {
            let v: serde_json::Value = r.get("body");
            match serde_json::from_value::<Message>(v) {
                Ok(m) => c.push(m),
                Err(e) => tracing::warn!(%thread, "unreadable message skipped: {e}"),
            }
        }
        Ok(c)
    }

    pub async fn has_client_message(&self, thread: Uuid, client: Uuid) -> Result<bool> {
        Ok(sqlx::query("select 1 from wgd_agent.messages where thread_id = $1 and client_id = $2")
            .bind(thread)
            .bind(client)
            .fetch_optional(&self.0)
            .await?
            .is_some())
    }

    /// The user's message, once (false: already there), and the thread's
    /// title from its first one.
    pub async fn add_user_message(&self, thread: Uuid, client: Uuid, message: &Message, text: &str) -> Result<bool> {
        let r = sqlx::query("insert into wgd_agent.messages (thread_id, client_id, body) values ($1, $2, $3) on conflict do nothing")
            .bind(thread)
            .bind(client)
            .bind(serde_json::to_value(message)?)
            .execute(&self.0)
            .await?;
        let title: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect();
        sqlx::query("update wgd_agent.threads set updated_at = now(), title = coalesce(title, $2) where id = $1")
            .bind(thread)
            .bind(title)
            .execute(&self.0)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn add_messages(&self, thread: Uuid, messages: &[Message]) -> Result<()> {
        let mut tx = self.0.begin().await?;
        for m in messages {
            // A user's message sent during a run (steer) keeps its client id.
            let client = m.metadata.steer.then(|| m.id.as_deref().and_then(|i| Uuid::parse_str(i).ok())).flatten().filter(|_| m.metadata.user_visible);
            sqlx::query("insert into wgd_agent.messages (thread_id, client_id, body) values ($1, $2, $3) on conflict do nothing")
                .bind(thread)
                .bind(client)
                .bind(serde_json::to_value(m)?)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("update wgd_agent.threads set updated_at = now() where id = $1").bind(thread).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn add_usage(&self, thread: Uuid, owner: &str, usage: &ProviderUsage) -> Result<()> {
        sqlx::query("insert into wgd_agent.usage (thread_id, owner, body) values ($1, $2, $3)")
            .bind(thread)
            .bind(owner)
            .bind(serde_json::to_value(usage)?)
            .execute(&self.0)
            .await?;
        Ok(())
    }

    /// A file for the user to download, in their thread.
    pub async fn add_file(&self, id: Uuid, thread: Uuid, owner: &str, name: &str, data: &[u8]) -> Result<()> {
        sqlx::query("insert into wgd_agent.files (id, thread_id, owner, name, size, data) values ($1, $2, $3, $4, $5, $6)")
            .bind(id)
            .bind(thread)
            .bind(owner)
            .bind(name)
            .bind(data.len() as i64)
            .bind(data)
            .execute(&self.0)
            .await?;
        Ok(())
    }

    /// A file of `thread`, if `owner` owns that thread (else None, like an unknown one).
    pub async fn file(&self, id: Uuid, thread: Uuid, owner: &str) -> Result<Option<(String, Vec<u8>)>> {
        let r = sqlx::query("select f.name, f.data from wgd_agent.files f join wgd_agent.threads t on t.id = f.thread_id where f.id = $1 and f.thread_id = $2 and t.owner = $3")
            .bind(id)
            .bind(thread)
            .bind(owner)
            .fetch_optional(&self.0)
            .await?;
        Ok(r.map(|r| (r.get("name"), r.get("data"))))
    }
}
