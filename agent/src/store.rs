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
//!
//! Shares (share.rs, docs/BACKLOG.md 09): `access` says whether and how a
//! member may open a thread (hers, or shared to read it or take part).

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
-- Shared threads (share.rs, docs/BACKLOG.md 09): who else may open a
-- conversation, to read it (`read`) or take part (`write`); who follows
-- it up (`threads.follow`, the owner or an invitee); who wrote each
-- message (`messages.author`: the member whose message or run it is;
-- none: the thread's owner, from before sharing).
create table if not exists wgd_agent.shares (
  thread_id uuid not null references wgd_agent.threads(id) on delete cascade,
  login text not null,
  role text not null,
  shared_by text not null,
  created_at timestamptz not null default now(),
  primary key (thread_id, login)
);
create index if not exists shares_login on wgd_agent.shares (login);
alter table wgd_agent.threads add column if not exists follow text;
alter table wgd_agent.messages add column if not exists author text;
-- A scheduled task shared (share.rs, docs/BACKLOG.md 09, second lot): its
-- runs' threads (schedule_runs.task), only those that ran as `owner` (the
-- member the task ran as when it was shared: never a thread of someone
-- else; a team task that changes owner does not open the new owner's
-- runs), past and to come, to read or take part. `shared_by`: who
-- invited, the owner herself or, for a team task, an admin on her behalf.
create table if not exists wgd_agent.task_shares (
  task text not null,
  owner text not null,
  shared_by text not null,
  login text not null,
  role text not null,
  created_at timestamptz not null default now(),
  primary key (task, owner, login)
);
-- Before admins could share a team task, who shared was always its owner.
alter table wgd_agent.task_shares add column if not exists owner text;
update wgd_agent.task_shares set owner = shared_by where owner is null;
alter table wgd_agent.task_shares alter column owner set not null;
do $m$ begin
  if exists (select 1 from pg_constraint where conname = 'task_shares_pkey' and pg_get_constraintdef(oid) like '%shared_by%') then
    alter table wgd_agent.task_shares drop constraint task_shares_pkey;
    alter table wgd_agent.task_shares add primary key (task, owner, login);
  end if;
end $m$;
create index if not exists task_shares_login on wgd_agent.task_shares (login);
create index if not exists schedule_runs_thread on wgd_agent.schedule_runs (thread_id) where thread_id is not null;
-- Who may open a thread besides its owner, and how (`via`): shared itself
-- (`share`), as a run of a shared task (`task`), or a sub-agent of one
-- of those (`parent`: read only, never shared on its own). Every access
-- check (api.rs, search.rs, journal.rs, tasks.rs, notify.rs, files)
-- reads this view; plain joins, so a filter on thread_id or login goes
-- down into each branch. Its `shared_by`: whose threads they are (a
-- shared thread's owner; a task share's `owner`, whoever invited).
create or replace view wgd_agent.shared_access as
  select s.thread_id, s.login, s.role, s.shared_by, s.created_at, null::text as task, 'share'::text as via
    from wgd_agent.shares s
  union all
  select r.thread_id, ts.login, ts.role, ts.owner, ts.created_at, ts.task, 'task'::text
    from wgd_agent.task_shares ts join wgd_agent.schedule_runs r on r.task = ts.task
    join wgd_agent.threads t on t.id = r.thread_id and t.owner = ts.owner
  union all
  select c.id, s.login, 'read'::text, s.shared_by, s.created_at, null::text, 'parent'::text
    from wgd_agent.shares s join wgd_agent.threads c on c.parent = s.thread_id and c.kind = 'sub' and c.owner = s.shared_by
  union all
  select c.id, ts.login, 'read'::text, ts.owner, ts.created_at, ts.task, 'parent'::text
    from wgd_agent.task_shares ts join wgd_agent.schedule_runs r on r.task = ts.task
    join wgd_agent.threads t on t.id = r.thread_id and t.owner = ts.owner
    join wgd_agent.threads c on c.parent = t.id and c.kind = 'sub' and c.owner = ts.owner;
-- Files attached in a thread (files.rs): who attached each (an invitee
-- taking part too, docs/BACKLOG.md 09); none: its owner, from before.
create table if not exists wgd_agent.thread_files (
  thread_id uuid not null references wgd_agent.threads(id) on delete cascade,
  id text not null,
  author text not null,
  created_at timestamptz not null default now(),
  primary key (thread_id, id)
);
-- The code workspace's machine (docs/BACKGROUND.md §6b), when the team may
-- use the server one in conversations: a conversation's choice ('tab' or
-- 'server'; null: its owner's default), and each member's default.
alter table wgd_agent.threads add column if not exists vm_host text;
create table if not exists wgd_agent.member_prefs (
  login text primary key,
  vm_host text,
  updated_at timestamptz not null default now()
);
-- A model per scheduled task or sub-agent (models.rs, docs/BACKLOG.md
-- 14): the thread's (a short name of the team's list; null: the team's
-- model), and the models a run's answers really came from (ids, as the
-- provider gave them).
alter table wgd_agent.threads add column if not exists model text;
alter table wgd_agent.runs add column if not exists model text;
"#;

const THREAD_COLS: &str = "id, title, created_at, updated_at, kind, status, summary, parent";

/// How a member may open a thread (docs/BACKLOG.md 09): hers, or shared
/// with her to take part in it, or to read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Owner,
    Write,
    Read,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Owner => "owner",
            Role::Write => "write",
            Role::Read => "read",
        }
    }

    /// An invitation's right as the API names it (`owner` is not one).
    pub fn parse(s: &str) -> Option<Role> {
        match s {
            "write" => Some(Role::Write),
            "read" => Some(Role::Read),
            _ => None,
        }
    }
}

/// A thread as a member may open it: hers or shared with her.
#[derive(Clone)]
pub struct Access {
    pub thread: Thread,
    pub owner: String,
    pub role: Role,
    /// Who follows it up (none: its owner).
    pub follow: Option<String>,
    /// How an invitee has it (None: hers): `share` (the thread itself),
    /// `task` (a run of a task shared with her), `parent` (a sub-agent of
    /// one of those, read only).
    pub via: Option<String>,
}

/// An invitation to a scheduled task (wgd_agent.task_shares).
#[derive(Clone, Debug)]
pub struct TaskInvite {
    pub task: String,
    /// Whose runs it opens (the member the task ran as when it was shared).
    pub owner: String,
    /// Who invited: that member, or an admin on her behalf (a team task).
    pub shared_by: String,
    pub role: Role,
}

fn task_invite(r: &sqlx::postgres::PgRow) -> Option<TaskInvite> {
    Some(TaskInvite { task: r.get("task"), owner: r.get("owner"), shared_by: r.get("shared_by"), role: Role::parse(&r.get::<String, _>("role"))? })
}

/// One invitation.
#[derive(Serialize, Clone, Debug)]
pub struct Share {
    pub login: String,
    pub role: String,
    pub shared_by: String,
    pub at: DateTime<Utc>,
}

fn access_row(r: &sqlx::postgres::PgRow, login: &str) -> Access {
    let owner: String = r.get("owner");
    let mine = owner == login;
    let role = if mine { Role::Owner } else { r.get::<Option<String>, _>("share_role").as_deref().and_then(Role::parse).unwrap_or(Role::Read) };
    let via = if mine { None } else { Some(r.try_get::<Option<String>, _>("via").ok().flatten().unwrap_or_else(|| "share".into())) };
    Access { thread: thread(r), owner, role, follow: r.get("follow"), via }
}

/// The best right `login` ($2) has on `t` through the shares
/// (`share_role`: write over read; none: not shared with her) and how
/// (`via`: the thread itself over its task over its parent).
const SHARED_LATERAL: &str = "left join lateral (
       select case when bool_or(x.role = 'write') then 'write' when count(*) > 0 then 'read' end as share_role,
              case when bool_or(x.via = 'share') then 'share' when bool_or(x.via = 'task') then 'task' when count(*) > 0 then 'parent' end as via
       from wgd_agent.shared_access x where x.thread_id = t.id and x.login = $2) a on true";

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
        sqlx::raw_sql(crate::notify::SCHEMA).execute(&pool).await.context("notifications schema")?;
        sqlx::raw_sql(crate::journal::SCHEMA).execute(&pool).await.context("journal schema")?;
        sqlx::raw_sql(crate::connectors::SCHEMA).execute(&pool).await.context("connectors schema")?;
        sqlx::raw_sql(crate::github::SCHEMA).execute(&pool).await.context("github schema")?;
        sqlx::raw_sql(crate::procedure::SCHEMA).execute(&pool).await.context("procedures schema")?;
        sqlx::raw_sql(crate::telegram::SCHEMA).execute(&pool).await.context("telegram schema")?;
        sqlx::raw_sql(crate::vm::jobs::SCHEMA).execute(&pool).await.context("vm jobs schema")?;
        sqlx::raw_sql(crate::tokens::SCHEMA).execute(&pool).await.context("tokens schema")?;
        sqlx::raw_sql(crate::mqtt::SCHEMA).execute(&pool).await.context("mqtt schema")?;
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

    /// The thread if `login` may open it: hers, or shared with her (else
    /// None, like an unknown one: a thread's existence is never told).
    pub async fn access(&self, id: Uuid, login: &str) -> Result<Option<Access>> {
        let cols = THREAD_COLS.split(", ").map(|c| format!("t.{c}")).collect::<Vec<_>>().join(", ");
        let r = sqlx::query(&format!(
            "select {cols}, t.owner, t.follow, a.share_role, a.via from wgd_agent.threads t
             {SHARED_LATERAL}
             where t.id = $1 and (t.owner = $2 or a.share_role is not null)"
        ))
        .bind(id)
        .bind(login)
        .fetch_optional(&self.0)
        .await?;
        Ok(r.map(|r| access_row(&r, login)))
    }

    /// The threads shared with `login`, newest first: each with its owner,
    /// her right and who follows it up.
    pub async fn shared_with(&self, login: &str) -> Result<Vec<Access>> {
        let cols = THREAD_COLS.split(", ").map(|c| format!("t.{c}")).collect::<Vec<_>>().join(", ");
        let rows = sqlx::query(&format!(
            "select {cols}, t.owner, t.follow, s.role as share_role from wgd_agent.shares s join wgd_agent.threads t on t.id = s.thread_id
             where s.login = $1 and t.owner <> $1 order by t.updated_at desc limit 200"
        ))
        .bind(login)
        .fetch_all(&self.0)
        .await?;
        Ok(rows.iter().map(|r| access_row(r, login)).collect())
    }

    /// Of `owner`'s threads, those shared: how many people each, who follows it up.
    pub async fn my_shares(&self, owner: &str) -> Result<std::collections::HashMap<Uuid, (i64, Option<String>)>> {
        let rows = sqlx::query(
            "select t.id, count(s.login) as n, t.follow from wgd_agent.threads t join wgd_agent.shares s on s.thread_id = t.id where t.owner = $1 group by t.id, t.follow",
        )
        .bind(owner)
        .fetch_all(&self.0)
        .await?;
        Ok(rows.iter().map(|r| (r.get("id"), (r.get("n"), r.get("follow")))).collect())
    }

    /// A thread's invitations, oldest first.
    pub async fn shares(&self, id: Uuid) -> Result<Vec<Share>> {
        let rows = sqlx::query("select login, role, shared_by, created_at from wgd_agent.shares where thread_id = $1 order by created_at, login").bind(id).fetch_all(&self.0).await?;
        Ok(rows.iter().map(|r| Share { login: r.get("login"), role: r.get("role"), shared_by: r.get("shared_by"), at: r.get("created_at") }).collect())
    }

    /// Invites `login` (or changes her right); true: she was not invited yet.
    pub async fn share(&self, id: Uuid, login: &str, role: Role, by: &str) -> Result<bool> {
        let r = sqlx::query(
            "insert into wgd_agent.shares (thread_id, login, role, shared_by) values ($1, $2, $3, $4)
             on conflict (thread_id, login) do update set role = excluded.role returning (xmax = 0) as new",
        )
        .bind(id)
        .bind(login)
        .bind(role.as_str())
        .bind(by)
        .fetch_one(&self.0)
        .await?;
        Ok(r.get("new"))
    }

    /// Takes `login`'s invitation back, her follow-up of it and her
    /// notifications of it (nothing of it is left to her); false: none.
    pub async fn unshare(&self, id: Uuid, login: &str) -> Result<bool> {
        let mut tx = self.0.begin().await?;
        let r = sqlx::query("delete from wgd_agent.shares where thread_id = $1 and login = $2").bind(id).bind(login).execute(&mut *tx).await?;
        sqlx::query("update wgd_agent.threads set follow = null where id = $1 and follow = $2").bind(id).bind(login).execute(&mut *tx).await?;
        sqlx::query("delete from wgd_agent.notifications where thread_id = $1 and login = $2").bind(id).bind(login).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(r.rows_affected() > 0)
    }

    /// The workspace's machine for a call of `login` in `thread`
    /// (docs/BACKGROUND.md §6b): the thread's kind, its own choice and its
    /// owner's default (`login`'s when the thread is unknown).
    pub async fn vm_choice(&self, thread: Option<Uuid>, login: &str) -> Result<(Option<String>, Option<String>, Option<String>)> {
        let r = sqlx::query(
            "select t.kind, t.vm_host, p.vm_host as pref
               from (select $2::text as login) me
               left join wgd_agent.threads t on t.id = $1
               left join wgd_agent.member_prefs p on p.login = coalesce(t.owner, me.login)",
        )
        .bind(thread)
        .bind(login)
        .fetch_one(&self.0)
        .await?;
        Ok((r.get("kind"), r.get("vm_host"), r.get("pref")))
    }

    /// A conversation's machine (None: its owner's default); false when
    /// `owner` has no such conversation.
    pub async fn set_thread_vm_host(&self, id: Uuid, owner: &str, host: Option<&str>) -> Result<bool> {
        let r = sqlx::query("update wgd_agent.threads set vm_host = $3 where id = $1 and owner = $2 and kind = 'chat'")
            .bind(id)
            .bind(owner)
            .bind(host)
            .execute(&self.0)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    /// A member's default machine for her conversations (None: the browser).
    pub async fn set_default_vm_host(&self, login: &str, host: Option<&str>) -> Result<()> {
        sqlx::query(
            "insert into wgd_agent.member_prefs (login, vm_host) values ($1, $2)
             on conflict (login) do update set vm_host = excluded.vm_host, updated_at = now()",
        )
        .bind(login)
        .bind(host)
        .execute(&self.0)
        .await?;
        Ok(())
    }

    /// Who follows the thread up (None: its owner).
    pub async fn set_follow(&self, id: Uuid, login: Option<&str>) -> Result<()> {
        sqlx::query("update wgd_agent.threads set follow = $2 where id = $1").bind(id).bind(login).execute(&self.0).await?;
        Ok(())
    }

    /// Nothing of `thread` is left to `login` (she may no longer open it):
    /// her follow-up of it, her notifications of it.
    pub async fn forget_thread_for(&self, thread: Uuid, login: &str) -> Result<()> {
        let mut tx = self.0.begin().await?;
        sqlx::query("update wgd_agent.threads set follow = null where id = $1 and follow = $2").bind(thread).bind(login).execute(&mut *tx).await?;
        sqlx::query("delete from wgd_agent.notifications where thread_id = $1 and login = $2").bind(thread).bind(login).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    /// The sub-agents a thread started (they are read with it, never shared alone).
    pub async fn subs_of(&self, thread: Uuid) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar("select id from wgd_agent.threads where parent = $1 and kind = 'sub'").bind(thread).fetch_all(&self.0).await?)
    }

    /// A task's invitations to the runs that ran as `owner`, oldest first
    /// (`shared_by`: who invited, she or an admin for the team's).
    pub async fn task_shares(&self, task: &str, owner: &str) -> Result<Vec<Share>> {
        let rows = sqlx::query("select login, role, shared_by, created_at from wgd_agent.task_shares where task = $1 and owner = $2 order by created_at, login")
            .bind(task)
            .bind(owner)
            .fetch_all(&self.0)
            .await?;
        Ok(rows.iter().map(|r| Share { login: r.get("login"), role: r.get("role"), shared_by: r.get("shared_by"), at: r.get("created_at") }).collect())
    }

    /// Every invitation of a task, with the owner whose runs it opens (a
    /// team task changes owner: the one it ran as then), oldest first.
    pub async fn task_shares_all(&self, task: &str) -> Result<Vec<(String, Share)>> {
        let rows = sqlx::query("select owner, login, role, shared_by, created_at from wgd_agent.task_shares where task = $1 order by created_at, login").bind(task).fetch_all(&self.0).await?;
        Ok(rows.iter().map(|r| (r.get("owner"), Share { login: r.get("login"), role: r.get("role"), shared_by: r.get("shared_by"), at: r.get("created_at") })).collect())
    }

    /// How a task is shared with `login`: whose runs each invitation opens
    /// to her, who invited her, the right.
    pub async fn task_shared_to(&self, task: &str, login: &str) -> Result<Vec<TaskInvite>> {
        let rows = sqlx::query("select task, owner, shared_by, role from wgd_agent.task_shares where task = $1 and login = $2 order by created_at").bind(task).bind(login).fetch_all(&self.0).await?;
        Ok(rows.iter().filter_map(task_invite).collect())
    }

    /// The tasks shared with `login` (another's runs).
    pub async fn tasks_shared_with(&self, login: &str) -> Result<Vec<TaskInvite>> {
        let rows = sqlx::query("select task, owner, shared_by, role from wgd_agent.task_shares where login = $1 and owner <> $1 order by created_at").bind(login).fetch_all(&self.0).await?;
        Ok(rows.iter().filter_map(task_invite).collect())
    }

    /// Shares the runs of `task` that ran as `owner` with `login`, `by`
    /// inviting (she or an admin), or changes her right (who invited
    /// stays); true: she was not invited yet.
    pub async fn task_share(&self, task: &str, owner: &str, by: &str, login: &str, role: Role) -> Result<bool> {
        let r = sqlx::query(
            "insert into wgd_agent.task_shares (task, owner, shared_by, login, role) values ($1, $2, $3, $4, $5)
             on conflict (task, owner, login) do update set role = excluded.role returning (xmax = 0) as new",
        )
        .bind(task)
        .bind(owner)
        .bind(by)
        .bind(login)
        .bind(role.as_str())
        .fetch_one(&self.0)
        .await?;
        Ok(r.get("new"))
    }

    /// Takes back `login`'s invitation(s) to `task` (the one to `owner`'s
    /// runs, or all of hers: she leaves); the threads it opened to her
    /// (runs and their sub-agents), to settle; None: there was none.
    pub async fn task_unshare(&self, task: &str, owner: Option<&str>, login: &str) -> Result<Option<Vec<Uuid>>> {
        let mut tx = self.0.begin().await?;
        let threads: Vec<Uuid> = sqlx::query_scalar("select distinct thread_id from wgd_agent.shared_access where task = $1 and login = $2 and ($3::text is null or shared_by = $3)")
            .bind(task)
            .bind(login)
            .bind(owner)
            .fetch_all(&mut *tx)
            .await?;
        let r = sqlx::query("delete from wgd_agent.task_shares where task = $1 and login = $2 and ($3::text is null or owner = $3)")
            .bind(task)
            .bind(login)
            .bind(owner)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok((r.rows_affected() > 0).then_some(threads))
    }

    /// The tasks of one memory (`prefix`: `team:` or `me:<login>:`) shared
    /// now (their keys).
    pub async fn shared_task_keys(&self, prefix: &str) -> Result<Vec<String>> {
        Ok(sqlx::query_scalar("select distinct task from wgd_agent.task_shares where left(task, length($1)) = $1").bind(prefix).fetch_all(&self.0).await?)
    }

    /// The invitations to tasks whose file is gone (`gone`, their keys) go:
    /// a task deleted takes its shares with it, and one written again
    /// under the same name starts unshared (#44). Each (thread, login)
    /// they opened, to settle, and each (task, invitee) taken back.
    pub async fn forget_gone_task_shares(&self, gone: &[String]) -> Result<(Vec<(Uuid, String)>, Vec<(String, String)>)> {
        let mut tx = self.0.begin().await?;
        let opened: Vec<(Uuid, String)> = sqlx::query_as("select distinct thread_id, login from wgd_agent.shared_access where task = any($1)").bind(gone).fetch_all(&mut *tx).await?;
        let gone: Vec<(String, String)> = sqlx::query_as("delete from wgd_agent.task_shares where task = any($1) returning task, login").bind(gone).fetch_all(&mut *tx).await?;
        tx.commit().await?;
        Ok((opened, gone))
    }

    /// A file attached in a thread, and who attached it.
    pub async fn add_thread_file(&self, thread: Uuid, id: &str, author: &str) -> Result<()> {
        sqlx::query("insert into wgd_agent.thread_files (thread_id, id, author) values ($1, $2, $3) on conflict do nothing").bind(thread).bind(id).bind(author).execute(&self.0).await?;
        Ok(())
    }

    /// Who attached each file of a thread (file id -> login), for those that say.
    pub async fn thread_file_authors(&self, thread: Uuid) -> Result<std::collections::HashMap<String, String>> {
        let rows = sqlx::query("select id, author from wgd_agent.thread_files where thread_id = $1").bind(thread).fetch_all(&self.0).await?;
        Ok(rows.iter().map(|r| (r.get("id"), r.get("author"))).collect())
    }

    /// Members gone (not in `members`): their invitations (to threads and
    /// to tasks), their follow-ups and their notifications of others'
    /// threads go. Each thread they could open that way: (thread, login).
    pub async fn forget_departed_shares(&self, members: &[String]) -> Result<Vec<(Uuid, String)>> {
        if members.is_empty() {
            return Ok(vec![]);
        }
        let mut tx = self.0.begin().await?;
        let gone: Vec<(Uuid, String)> = sqlx::query_as("select distinct thread_id, login from wgd_agent.shared_access where login <> all($1)").bind(members).fetch_all(&mut *tx).await?;
        sqlx::query("delete from wgd_agent.shares where login <> all($1)").bind(members).execute(&mut *tx).await?;
        sqlx::query("delete from wgd_agent.task_shares where login <> all($1)").bind(members).execute(&mut *tx).await?;
        sqlx::query("update wgd_agent.threads set follow = null where follow is not null and follow <> all($1)").bind(members).execute(&mut *tx).await?;
        for (t, l) in &gone {
            sqlx::query("delete from wgd_agent.notifications where thread_id = $1 and login = $2").bind(t).bind(l).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(gone)
    }

    /// Who wrote each message of a thread (oi-kit's message id -> login),
    /// for the messages that say.
    pub async fn authors(&self, thread: Uuid) -> Result<std::collections::HashMap<String, String>> {
        let rows = sqlx::query("select body->>'id' as mid, author from wgd_agent.messages where thread_id = $1 and author is not null").bind(thread).fetch_all(&self.0).await?;
        Ok(rows.iter().filter_map(|r| Some((r.get::<Option<String>, _>("mid")?, r.get("author")))).collect())
    }

    /// Who ran the thread last (the member whose rights its run had: its
    /// open gates wait for her); None: it never ran.
    pub async fn last_actor(&self, thread: Uuid) -> Result<Option<String>> {
        Ok(sqlx::query_scalar("select owner from wgd_agent.runs where thread_id = $1 order by started_at desc limit 1").bind(thread).fetch_optional(&self.0).await?)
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
    pub async fn add_user_message(&self, thread: Uuid, client: Uuid, message: &Message, text: &str, author: Option<&str>) -> Result<bool> {
        let r = sqlx::query("insert into wgd_agent.messages (thread_id, client_id, body, author) values ($1, $2, $3, $4) on conflict do nothing")
            .bind(thread)
            .bind(client)
            .bind(serde_json::to_value(message)?)
            .bind(author)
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
        self.add_messages_by(thread, messages, None).await
    }

    /// `add_messages`, saying whose they are (the run's member).
    pub async fn add_messages_by(&self, thread: Uuid, messages: &[Message], author: Option<&str>) -> Result<()> {
        let mut tx = self.0.begin().await?;
        for m in messages {
            // A user's message sent during a run (steer) keeps its client id.
            let client = m.metadata.steer.then(|| m.id.as_deref().and_then(|i| Uuid::parse_str(i).ok())).flatten().filter(|_| m.metadata.user_visible);
            sqlx::query("insert into wgd_agent.messages (thread_id, client_id, body, author) values ($1, $2, $3, $4) on conflict do nothing")
                .bind(thread)
                .bind(client)
                .bind(serde_json::to_value(m)?)
                .bind(author)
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

    /// A file of `thread`, if `login` may open that thread, hers or shared
    /// with her (else None, like an unknown one).
    pub async fn file(&self, id: Uuid, thread: Uuid, login: &str) -> Result<Option<(String, Vec<u8>)>> {
        let r = sqlx::query(
            "select f.name, f.data from wgd_agent.files f join wgd_agent.threads t on t.id = f.thread_id where f.id = $1 and f.thread_id = $2
             and (t.owner = $3 or exists (select 1 from wgd_agent.shared_access s where s.thread_id = t.id and s.login = $3))",
        )
            .bind(id)
            .bind(thread)
            .bind(login)
            .fetch_optional(&self.0)
            .await?;
        Ok(r.map(|r| (r.get("name"), r.get("data"))))
    }
}

#[cfg(test)]
mod tests {
    use super::Role;

    #[test]
    fn share_roles() {
        // What an invitation may give: reading or taking part, never the owner's.
        assert_eq!(Role::parse("read"), Some(Role::Read));
        assert_eq!(Role::parse("write"), Some(Role::Write));
        assert_eq!(Role::parse("owner"), None);
        assert_eq!(Role::parse("WRITE"), None);
        for r in [Role::Read, Role::Write] {
            assert_eq!(Role::parse(r.as_str()), Some(r));
        }
    }
}
