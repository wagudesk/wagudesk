#!/usr/bin/env bash
# stack/pg-rename.sh on real Postgres (pgvector:pg16) volumes made as a team
# from before 2026-12-24 has them (role and database `ironclaw`, the image's
# POSTGRES_USER superuser), nothing real touched:
#   1. the stack running: dump first (0600, restorable), the agent stopped,
#      role and database renamed, data and ownership kept, no temporary role
#      left, the agent's URL (TCP, password) works, a second run does nothing;
#   2. the stack down: a throwaway container on the volume, then the stack's
#      Postgres (POSTGRES_USER=wagudesk) starts on it and the agent connects;
#   3. an MD5 password (cleared by a rename): set again from customer.env;
#   4. a new team (no volume): nothing to do.
#
#   tests/pg-rename.sh        (needs docker)
set -euo pipefail

HERE=$(cd "$(dirname "$0")/.." && pwd)
T=$(mktemp -d /tmp/wgd-pg-rename.XXXXXX)
IMG=pgvector/pgvector:pg16
PW='pw-Ok_42-x'
NET=wgd-pgr-net
pass=0
ok() { echo "ok - $*"; pass=$((pass + 1)); }
die() { echo "FAIL - $*" >&2; exit 1; }
cleanup() {
	docker rm -f wagudesk-pgra-postgres-1 wagudesk-pgra-agent-1 wagudesk-pgrb-postgres-1 wagudesk-pgrb-pg-rename wagudesk-pgrc-postgres-1 >/dev/null 2>&1 || true
	docker volume rm -f wagudesk-pgra_pg wagudesk-pgrb_pg wagudesk-pgrc_pg >/dev/null 2>&1 || true
	docker network rm $NET >/dev/null 2>&1 || true
	rm -rf "$T"
}
trap cleanup EXIT
cleanup; T=$(mktemp -d /tmp/wgd-pg-rename.XXXXXX)
command -v docker >/dev/null && docker info >/dev/null 2>&1 || die "no docker"
docker network create $NET >/dev/null

# A team's Postgres as before the rename (role and database ironclaw).
# $1 project, $2 extra docker args (before the image), $3 extra postgres args.
old_pg() {
	docker run -d --name "$1-postgres-1" --network $NET --network-alias "$1-db" \
		--label "com.docker.compose.project=$1" --label com.docker.compose.service=postgres \
		-v "$1_pg:/var/lib/postgresql/data" -e POSTGRES_USER=ironclaw -e POSTGRES_DB=ironclaw -e POSTGRES_PASSWORD="$PW" \
		${2:-} $IMG postgres ${3:-} >/dev/null
	for _ in $(seq 60); do docker exec "$1-postgres-1" pg_isready -U ironclaw -q 2>/dev/null && break; sleep 1; done
	sleep 2
	docker exec -i "$1-postgres-1" psql -U ironclaw -d ironclaw -qtAX -v ON_ERROR_STOP=1 >/dev/null <<-'EOF'
		create extension if not exists vector;
		create schema wgd_agent;
		create table wgd_agent.notes(id int primary key, body text, emb vector(3));
		insert into wgd_agent.notes values (1, 'bonjour', '[1,2,3]'), (2, 'salut', '[4,5,6]');
	EOF
}
team_dir() { mkdir -p "$T/$1"; printf 'CUSTOMER=%s\nPOSTGRES_PASSWORD=%s\n' "$1" "$PW" >"$T/$1/customer.env"; }
q() { docker exec -i "$1" psql -U wagudesk -d wagudesk -qtAX -c "$2"; }
# As the agent connects: another container, TCP, the stack's URL.
agent_url() { docker run --rm --network $NET -e PGPASSWORD="$PW" $IMG psql "postgres://wagudesk@$1-db:5432/wagudesk" -qtAX -c "select current_user || '@' || current_database() || ':' || (select count(*) from wgd_agent.notes)"; }

# 1. The stack running.
team_dir pgra
old_pg wagudesk-pgra
docker run -d --name wagudesk-pgra-agent-1 --label com.docker.compose.project=wagudesk-pgra --label com.docker.compose.service=agent alpine:3.20 sleep infinity >/dev/null
out=$(bash "$HERE/stack/pg-rename.sh" pgra "$T/pgra" 2>&1) || die "pg-rename: $out"
echo "$out"
! echo "$out" | grep -qF "$PW" || die "password printed"
dump=$(ls "$T"/pgra/pg-rename-*.dump)
[ "$(stat -c %a "$dump")" = 600 ] || die "dump mode"
docker exec -i wagudesk-pgra-postgres-1 pg_restore -l <"$dump" | grep -q "TABLE DATA wgd_agent notes" || die "dump not restorable"
ok "dump taken first (0600, restorable)"
[ "$(docker inspect -f '{{.State.Running}}' wagudesk-pgra-agent-1)" = false ] && echo "$out" | grep -q "agent stopped" || die "agent still running"
ok "agent stopped"
[ "$(q wagudesk-pgra-postgres-1 "select string_agg(rolname, ',' order by rolname) from pg_roles where rolname in ('ironclaw', 'wagudesk', 'wgd_rename')")" = wagudesk ] || die "roles"
[ "$(q wagudesk-pgra-postgres-1 "select string_agg(datname, ',' order by datname) from pg_database where datname in ('ironclaw', 'wagudesk')")" = wagudesk ] || die "databases"
[ "$(q wagudesk-pgra-postgres-1 "select oid from pg_roles where rolname = 'wagudesk'")" = 10 ] || die "not the bootstrap superuser"
ok "role and database renamed, no temporary role left, still the bootstrap superuser"
[ "$(q wagudesk-pgra-postgres-1 "select string_agg(id || ':' || body || ':' || emb::text, ',' order by id) from wgd_agent.notes")" = "1:bonjour:[1,2,3],2:salut:[4,5,6]" ] || die "data"
[ "$(q wagudesk-pgra-postgres-1 "select tableowner from pg_tables where tablename = 'notes'")" = wagudesk ] || die "owner"
ok "data (pgvector) and ownership kept"
[ "$(agent_url wagudesk-pgra)" = "wagudesk@wagudesk:2" ] || die "agent URL"
ok "agent-style connection with the new URL (password kept)"
out=$(bash "$HERE/stack/pg-rename.sh" pgra "$T/pgra" 2>&1) || die "second run: $out"
echo "$out" | grep -q "already named wagudesk, nothing to do" && [ "$(ls "$T"/pgra/pg-rename-*.dump | wc -l)" = 1 ] || die "second run: $out"
ok "second run: nothing to do (no new dump)"

# 2. The stack down: a throwaway container; then the stack's Postgres on it.
team_dir pgrb
old_pg wagudesk-pgrb
docker rm -f wagudesk-pgrb-postgres-1 >/dev/null
out=$(bash "$HERE/stack/pg-rename.sh" pgrb "$T/pgrb" 2>&1) || die "pg-rename (down): $out"
echo "$out" | grep -q "done: role and database wagudesk" || die "down: $out"
[ -z "$(docker ps -aq --filter name=wagudesk-pgrb-pg-rename)" ] || die "throwaway container left"
docker run -d --name wagudesk-pgrb-postgres-1 --network $NET --network-alias wagudesk-pgrb-db -v wagudesk-pgrb_pg:/var/lib/postgresql/data \
	-e POSTGRES_USER=wagudesk -e POSTGRES_DB=wagudesk -e POSTGRES_PASSWORD="$PW" $IMG >/dev/null
for _ in $(seq 60); do docker exec wagudesk-pgrb-postgres-1 pg_isready -U wagudesk -q 2>/dev/null && break; sleep 1; done
sleep 1
[ "$(agent_url wagudesk-pgrb)" = "wagudesk@wagudesk:2" ] || die "agent URL after a down rename"
ok "stack down: renamed on its volume, the new stack's Postgres serves it"

# 3. An MD5 password: cleared by the rename, set again.
team_dir pgrc
old_pg wagudesk-pgrc "-e POSTGRES_HOST_AUTH_METHOD=md5 -e POSTGRES_INITDB_ARGS=--auth-host=md5" "-c password_encryption=md5"
[ "$(docker exec wagudesk-pgrc-postgres-1 psql -U ironclaw -d ironclaw -qtAX -c "select left(rolpassword, 3) from pg_authid where rolname = 'ironclaw'")" = md5 ] || die "not an md5 password"
out=$(bash "$HERE/stack/pg-rename.sh" pgrc "$T/pgrc" 2>&1) || die "pg-rename (md5): $out"
echo "$out" | grep -q "MD5 password set again" || die "md5: $out"
! echo "$out" | grep -qF "$PW" || die "password printed (md5)"
[ "$(agent_url wagudesk-pgrc)" = "wagudesk@wagudesk:2" ] || die "agent URL (md5)"
ok "MD5 password set again from customer.env (by environment), agent connects"

# 4. A new team.
team_dir pgrd
out=$(bash "$HERE/stack/pg-rename.sh" pgrd "$T/pgrd" 2>&1) || die "new team: $out"
echo "$out" | grep -q "nothing to rename" || die "new team: $out"
ok "new team: nothing to do"

echo "pg-rename: $pass passed"
