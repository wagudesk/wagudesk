#!/usr/bin/env bash
# The stack's Postgres role and database renamed to `wagudesk`, for a team
# whose `pg` volume was made before 2026-12-24 (both were named `ironclaw`,
# after the previous agent). Run by `wgd deploy` and `wgd up` before the
# stack starts (cp/src/legacy.rs); idempotent: nothing to do once renamed,
# or for a new team.
#
#   pg-rename.sh <id> <team dir>     (<team dir>: customers/<id>/, its
#                                     customer.env; the dump goes there)
#
# 1. The stack's postgres container; the stack down, a throwaway one on its
#    volume (no network). No volume: a new team, nothing to do.
# 2. Nothing to do without a role or a database `ironclaw`.
# 3. A dump of the database (pg_dump -Fc) to <team dir>/pg-rename-<time>.dump
#    (0600), before anything changes.
# 4. The agent stopped (it must hold no connection; `up` starts it again).
# 5. A temporary superuser (wgd_rename, local socket only) renames the role:
#    `ironclaw` is the bootstrap superuser (POSTGRES_USER at initdb), which
#    can be neither dropped nor have its objects reassigned; renamed, it
#    keeps its OID, so it still owns everything, and its SCRAM password (an
#    MD5 one is cleared by a rename: set again from the stack's password).
#    Then the database is renamed and the temporary role dropped.
# 6. The new names checked over TCP with the stack's password, as the agent
#    connects.
# The password goes by environment only (never in argv, never printed).
set -euo pipefail

id=${1:?usage: pg-rename.sh <id> <team dir>}
dir=${2:?usage: pg-rename.sh <id> <team dir>}
[[ "$id" =~ ^[a-z0-9][a-z0-9-]{0,39}$ ]] || { echo "bad id: $id" >&2; exit 2; }
OLD=ironclaw NEW=wagudesk TMP=wgd_rename
p="wagudesk-$id"
image=${PG_IMAGE:-pgvector/pgvector:pg16}
say() { echo "  pg-rename $id: $*"; }
die() { echo "  pg-rename $id: FAILED: $*" >&2; exit 1; }

pg=$(docker ps -q --filter "label=com.docker.compose.project=$p" --filter label=com.docker.compose.service=postgres)
if [ -z "$pg" ]; then
	docker volume inspect "${p}_pg" >/dev/null 2>&1 || { say "no database yet, nothing to rename"; exit 0; }
	tmp="$p-pg-rename"
	docker rm -f "$tmp" >/dev/null 2>&1 || true
	pg=$(docker run -d --name "$tmp" --network none -v "${p}_pg:/var/lib/postgresql/data" -e POSTGRES_PASSWORD=unused "$image")
	trap 'docker rm -f "$tmp" >/dev/null 2>&1 || true' EXIT
	for _ in $(seq 60); do docker exec "$pg" pg_isready -q 2>/dev/null && break; sleep 1; done
	docker exec "$pg" pg_isready -q || die "postgres did not start on ${p}_pg"
fi

# Local connections are trusted in the image: any existing role connects.
q() { local u=$1; shift; docker exec -i "$pg" psql -U "$u" -d postgres -qtAX -v ON_ERROR_STOP=1 "$@"; }
u=
for r in $NEW $OLD $TMP; do q "$r" -c 'select 1' >/dev/null 2>&1 && { u=$r; break; }; done
[ -n "$u" ] || die "no role to connect with ($NEW, $OLD)"
roles=,$(q "$u" -c "select string_agg(rolname, ',') from pg_roles where rolname in ('$OLD', '$NEW', '$TMP')"),
dbs=,$(q "$u" -c "select string_agg(datname, ',') from pg_database where datname in ('$OLD', '$NEW')"),
has() { [[ $1 == *",$2,"* ]]; }

if ! has "$roles" $OLD && ! has "$dbs" $OLD; then
	if has "$roles" $TMP; then q "$u" -c "DROP ROLE $TMP" && say "leftover role $TMP dropped"; fi
	say "already named $NEW, nothing to do"
	exit 0
fi
has "$roles" $OLD && has "$roles" $NEW && die "roles $OLD and $NEW both exist: by hand"
has "$dbs" $OLD && has "$dbs" $NEW && die "databases $OLD and $NEW both exist: by hand"

pw=$(sed -n 's/^POSTGRES_PASSWORD=//p' "$dir/customer.env" | tail -n 1)
[ -n "$pw" ] || die "no POSTGRES_PASSWORD in $dir/customer.env"
export WGD_PG_PASSWORD=$pw PGPASSWORD=$pw

if has "$dbs" $OLD; then
	dump="$dir/pg-rename-$(date -u +%Y%m%dT%H%M%SZ).dump"
	(umask 077 && docker exec "$pg" pg_dump -U "$u" -d $OLD -Fc >"$dump") || die "pg_dump"
	say "database $OLD dumped to $dump ($(du -h "$dump" | cut -f1))"
fi

agent=$(docker ps -q --filter "label=com.docker.compose.project=$p" --filter label=com.docker.compose.service=agent)
if [ -n "$agent" ]; then
	docker stop "$agent" >/dev/null
	say "agent stopped (started again by the stack's up)"
fi

if has "$roles" $OLD; then
	md5=$(q "$u" -c "select coalesce(rolpassword like 'md5%', false) from pg_authid where rolname = '$OLD'")
	has "$roles" $TMP || q "$u" -c "CREATE ROLE $TMP SUPERUSER LOGIN"
	q $TMP -c "select pg_terminate_backend(pid) from pg_stat_activity where usename = '$OLD'" >/dev/null
	q $TMP -c "ALTER ROLE $OLD RENAME TO $NEW"
	if [ "$md5" = t ]; then
		docker exec -i -e WGD_PG_PASSWORD "$pg" psql -U $TMP -d postgres -qtAX -v ON_ERROR_STOP=1 >/dev/null <<-EOF
			\getenv pw WGD_PG_PASSWORD
			ALTER ROLE $NEW PASSWORD :'pw';
		EOF
		say "role $OLD renamed to $NEW (its MD5 password set again)"
	else
		say "role $OLD renamed to $NEW (password kept)"
	fi
fi
if has "$dbs" $OLD; then
	q $NEW -c "select pg_terminate_backend(pid) from pg_stat_activity where datname = '$OLD'" >/dev/null
	q $NEW -c "ALTER DATABASE $OLD RENAME TO $NEW"
	say "database $OLD renamed to $NEW"
fi
q $NEW -c "DROP ROLE IF EXISTS $TMP"

# As the agent connects: TCP, password (sslmode=require in the stack, the
# throwaway container has no certificate: prefer).
docker exec -e PGPASSWORD "$pg" psql "host=127.0.0.1 user=$NEW dbname=$NEW" -qtAX -c 'select 1' >/dev/null \
	|| die "$NEW cannot connect to $NEW with the stack's password"
n=$(docker exec "$pg" psql -U $NEW -d $NEW -qtAX -c "select count(*) from information_schema.tables where table_schema not in ('pg_catalog', 'information_schema')")
say "done: role and database $NEW ($n tables), password checked"
