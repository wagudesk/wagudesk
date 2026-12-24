#!/usr/bin/env bash
# Backups end to end (stack/backup, cp/src/backup.rs), nothing real touched:
# a real S3 server (SeaweedFS, keys AK/SK, its own containers) on
# 127.0.0.1:19000, a synthetic team "bkt" (Postgres with pgvector, an
# "agent" container, its attach volume, customers/bkt/ files) in a
# temporary wgd root, a throwaway age key.
#
#   backup.sh -> the object is age-encrypted, nothing readable without the
#   key, a wrong key fails; wgd backup list; wgd backup restore --to (same
#   files, database dump, volume); wgd backup restore --apply (database,
#   volume, files back after changes; containers stopped then started;
#   previous files kept); retention pruning (fixed dates, expected set).
#
#   tests/backup.sh        (needs docker, age-keygen, cargo build of wgd)
set -euo pipefail

HERE=$(cd "$(dirname "$0")/.." && pwd)
WGD=${WGD:-$HERE/target/release/wgd}
T=$(mktemp -d /tmp/wgd-backup-test.XXXXXX)
P=wagudesk-bkt
PORT=19000
pass=0
ok() { echo "ok - $*"; pass=$((pass + 1)); }
die() { echo "FAIL - $*" >&2; exit 1; }
cleanup() {
	docker rm -f wgd-bkt-s3 $P-postgres-1 $P-agent-1 >/dev/null 2>&1 || true
	docker volume rm -f ${P}_attach >/dev/null 2>&1 || true
	rm -rf "$T"
}
trap cleanup EXIT

[ -x "$WGD" ] || die "no $WGD (cargo build --release -p wgd)"
docker build -q -t wagudesk-backup "$HERE/stack/backup" >/dev/null

# S3: SeaweedFS (data inside its container), one identity AK / SK, a
# bucket "wgdtest".
cat >"$T/s3.json" <<'EOF'
{"identities": [{"name": "test", "credentials": [{"accessKey": "AK", "secretKey": "SK"}],
  "actions": ["Admin", "Read", "Write", "List", "Tagging"]}]}
EOF
chmod 644 "$T/s3.json"
docker run -d --name wgd-bkt-s3 --network host -v "$T/s3.json:/s3.json:ro" chrislusf/seaweedfs server \
	-dir=/tmp -ip=127.0.0.1 -ip.bind=127.0.0.1 -master.port=19333 -volume.port=19080 -filer.port=19888 \
	-s3 -s3.port=$PORT -s3.config=/s3.json >/dev/null
S3ENV="$T/s3.env"
printf 'RCLONE_CONFIG_WGD_TYPE=s3\nRCLONE_CONFIG_WGD_PROVIDER=Ceph\nRCLONE_CONFIG_WGD_ENDPOINT=http://127.0.0.1:%s\nRCLONE_CONFIG_WGD_REGION=us-east-1\nRCLONE_CONFIG_WGD_FORCE_PATH_STYLE=true\nRCLONE_CONFIG_WGD_NO_CHECK_BUCKET=true\nRCLONE_CONFIG_WGD_ACCESS_KEY_ID=AK\nRCLONE_CONFIG_WGD_SECRET_ACCESS_KEY=SK\nBUCKET=wgdtest\nPREFIX=test\n' $PORT >"$S3ENV"
# rclone against it (the tools image).
R() { docker run --rm -i --network host --env-file "$S3ENV" --entrypoint rclone wagudesk-backup -q "$@"; }
for i in $(seq 60); do R mkdir wgd:wgdtest 2>/dev/null && break; [ "$i" = 60 ] && die "S3 server not up"; sleep 1; done

# The team's key, and another one.
age-keygen -o "$T/key.txt" 2>/dev/null
age-keygen -o "$T/other.txt" 2>/dev/null
REC=$(age-keygen -y "$T/key.txt")

# A wgd root: wagudesk.toml, stack/ (this repo's), the team's files.
mkdir -p "$T/root/.data/customers"
ln -s "$HERE/stack" "$T/root/stack"
cat >"$T/root/wagudesk.toml" <<EOF
[github]
org = "x"
template_repo = "x"
repo_prefix = "ws-"
token_gopass = "x"
[llm]
model = "x"
[stack]
base_port = 3100
[gopass]
prefix = "wgd-test-none"
[public]
domain = "example.test"
[deploy]
ssh = "nowhere.invalid"
dir = "/nonexistent"
[backup]
enabled = true
endpoint = "http://127.0.0.1:$PORT"
bucket = "wgdtest"
prefix = "test"
keep_daily = 3
keep_weekly = 2
keep_monthly = 2
EOF
C="$T/root/.data/customers/bkt"
mkdir -p "$C"/{repos/site.git,work/p1,www/live/v1,ws,mcp,git,persona,gateway}
echo "repo object" >"$C/repos/site.git/HEAD"
echo "proposal" >"$C/work/p1/index.md"
echo "<h1>live</h1>" >"$C/www/live/v1/index.html"
ln -s v1 "$C/www/live/current"
echo "workspace SECRET-MARKER-42" >"$C/ws/customer.toml"
echo "[]" >"$C/mcp/users.json"
echo "deploy key" >"$C/git/deploy_key"; chmod 600 "$C/git/deploy_key"
echo "persona" >"$C/persona/SYSTEM.md"
echo "users" >"$C/gateway/users.caddy"
printf "CUSTOMER=bkt\nPOSTGRES_PASSWORD=x\n" >"$C/customer.env"; chmod 600 "$C/customer.env"
echo "LLM_API_KEY=x" >"$C/secrets.env"; chmod 600 "$C/secrets.env"
cp -a "$C" "$T/original"

# The stack: Postgres (pgvector), an "agent", the attach volume. Postgres
# as a team made before the rename has it (role and database `ironclaw`):
# the first backup dumps that one, then stack/pg-rename.sh renames it.
L="--label com.docker.compose.project=$P"
docker run -d --name $P-postgres-1 $L --label com.docker.compose.service=postgres \
	-e POSTGRES_USER=ironclaw -e POSTGRES_DB=ironclaw -e POSTGRES_PASSWORD=x pgvector/pgvector:pg16 >/dev/null
docker volume create ${P}_attach >/dev/null
docker run --rm -v ${P}_attach:/h alpine:3.20 sh -c 'mkdir -p /h/users && echo memory-v1 > /h/users/notes && chown -R 1000:1000 /h/users'
docker run -d --name $P-agent-1 $L --label com.docker.compose.service=agent -v ${P}_attach:/attach alpine:3.20 sleep infinity >/dev/null
for _ in $(seq 60); do docker exec $P-postgres-1 pg_isready -U ironclaw -q 2>/dev/null && break; sleep 1; done
sleep 2
psql() { docker exec -i $P-postgres-1 psql -U ironclaw -qtAX -d ironclaw "$@"; }
psql -c "create extension if not exists vector; create table notes(id int primary key, body text, emb vector(3)); insert into notes values (1, 'hello', '[1,2,3]'), (2, 'world', '[4,5,6]');"

# 1. Backup (as the server's timer runs it).
CONF="$T/conf"
mkdir -p "$CONF/keys"; chmod 700 "$CONF" "$CONF/keys"
printf 'WGD_DIR=%s\nIMAGE=wagudesk-backup\nKEEP_DAILY=3\nKEEP_WEEKLY=2\nKEEP_MONTHLY=2\n' "$T/root/.data" >"$CONF/backup.conf"
cp "$S3ENV" "$CONF/s3.env"
echo "$REC" >"$CONF/keys/bkt"
out=$(WGD_BACKUP_CONF="$CONF" bash "$HERE/stack/backup/backup.sh" 2>&1) || die "backup.sh: $out"
echo "$out"
echo "$out" | grep -qE '^backup bkt: ok [0-9]{8}T[0-9]{6}Z\.tar\.zst\.age .* 1 kept, 0 pruned$' || die "backup line: $out"
ok "backup.sh: one line, ok"
obj=$(R lsf wgd:wgdtest/test/bkt/)
[ "$(echo "$obj" | wc -l)" = 1 ] || die "objects: $obj"
ok "object test/bkt/$obj in the bucket"
# The database renamed (as `wgd deploy` does), the agent started again;
# the next backups dump `wagudesk` (the container's env still says ironclaw).
out=$(bash "$HERE/stack/pg-rename.sh" bkt "$C" 2>&1) || die "pg-rename.sh: $out"
echo "$out" | grep -q "done: role and database wagudesk" || die "pg-rename: $out"
docker start $P-agent-1 >/dev/null
psql() { docker exec -i $P-postgres-1 psql -U wagudesk -qtAX -d wagudesk "$@"; }
[ "$(psql -c "select count(*) from notes")" = 2 ] || die "data after the rename"
rm -f "$C"/pg-rename-*.dump
ok "database renamed to wagudesk (stack/pg-rename.sh), data kept"
# Again the same day: the day keeps its newest only.
sleep 1
out=$(WGD_BACKUP_CONF="$CONF" bash "$HERE/stack/backup/backup.sh" bkt 2>&1) || die "backup.sh (2): $out"
echo "$out" | grep -qE ' 1 kept, 1 pruned$' || die "second backup: $out"
obj2=$(R lsf wgd:wgdtest/test/bkt/)
[ "$obj2" != "$obj" ] && [ "$(echo "$obj2" | wc -l)" = 1 ] || die "objects after the second: $obj2"
obj=$obj2
ok "second backup the same day: the first one pruned"
# A team without a key, or without its stack: FAILED, exit 1, the others go on.
out=$(WGD_BACKUP_CONF="$CONF" bash "$HERE/stack/backup/backup.sh" nokey bkt 2>&1) && die "exit 0 with a failure"
echo "$out" | grep -q '^backup nokey: FAILED (no' && echo "$out" | grep -q '^backup bkt: ok' || die "failure line: $out"
[ -z "$(ls /var/tmp | grep wagudesk-backup)" ] || die "staging left in /var/tmp"
obj=$(R lsf wgd:wgdtest/test/bkt/)
ok "a failing team: FAILED line, exit 1, the next team backed up, no staging left"

# 2. Encrypted: age header, no plain text; a wrong key fails.
R cat "wgd:wgdtest/test/bkt/$obj" >"$T/object"
head -c 21 "$T/object" | grep -q '^age-encryption.org/v1' || die "not an age file"
! grep -qa SECRET-MARKER-42 "$T/object" || die "plain text in the object"
age -d -i "$T/other.txt" "$T/object" >/dev/null 2>&1 && die "decrypted with another key"
age -d -i "$T/key.txt" "$T/object" | zstd -dq | tar -tf - | LC_ALL=C sort | tr '\n' ' ' | grep -qx 'MANIFEST files.tar home.tar postgres.dump ' || die "archive contents"
ok "age-encrypted for the team's key only; contents MANIFEST, postgres.dump, home.tar, files.tar"

export AWS_ACCESS_KEY_ID=AK AWS_SECRET_ACCESS_KEY=SK
W() { "$WGD" --root "$T/root" "$@"; }

# 3. wgd backup list.
W backup list bkt | grep -q "^$obj " || die "wgd backup list"
ok "wgd backup list"

# 4. Restore to a directory: same files, dump, volume.
W backup restore bkt latest --to "$T/out" --identity "$T/key.txt" >/dev/null
diff -r --no-dereference "$T/original" "$T/out/files" || die "files differ"
[ "$(stat -c %a "$T/out/files/git/deploy_key")" = 600 ] || die "mode of deploy_key"
grep -qx customer=bkt "$T/out/MANIFEST" || die MANIFEST
tar -xOf "$T/out/home.tar" ./users/notes | grep -qx memory-v1 || die "attach volume"
docker exec -i $P-postgres-1 pg_restore -l <"$T/out/postgres.dump" | grep -q "TABLE DATA public notes" || die "dump"
ok "wgd backup restore --to: identical files (modes, links), dump, home volume"
W backup restore bkt latest --to "$T/out2" --identity "$T/other.txt" >/dev/null 2>&1 && die "restore with another key"
ok "wgd backup restore with another key fails"

# 5. Changes, then restore --apply.
psql -c "update notes set body = 'changed'; insert into notes values (3, 'new', '[0,0,0]'); create table extra(x int);"
rm -rf "$C/work/p1"; echo "changed" >"$C/ws/customer.toml"; echo junk >"$C/newfile"
docker run --rm -v ${P}_attach:/h alpine:3.20 sh -c 'echo memory-v2 > /h/users/notes; echo x > /h/stray'
out=$(W backup restore bkt latest --apply --identity "$T/key.txt" 2>&1) || die "apply: $out"
echo "$out" | grep -q "stopping 1 containers" || die "agent not stopped: $out"
[ "$(psql -c "select string_agg(id || ':' || body || ':' || emb::text, ',' order by id) from notes")" = "1:hello:[1,2,3],2:world:[4,5,6]" ] || die "database not restored"
[ -z "$(psql -c "select 1 from pg_tables where tablename = 'extra'")" ] || die "extra table left"
[ -n "$(psql -d postgres -c "select 1 from pg_database where datname like 'wagudesk_pre_restore_%'")" ] || die "previous database not kept"
ok "--apply: database as backed up (pgvector)"
docker run --rm -v ${P}_attach:/h alpine:3.20 sh -c 'cat /h/users/notes; ls /h; stat -c %u /h/users/notes' | tr '\n' ' ' | grep -qx 'memory-v1 users 1000 ' || die "attach volume not restored"
ok "--apply: home volume as backed up (owner kept, stray file gone)"
for f in work/p1/index.md ws/customer.toml; do cmp -s "$T/original/$f" "$C/$f" || die "$f not restored"; done
pre=$(ls -d "$C"/.pre-restore-*)
[ "$(cat "$pre/ws/customer.toml")" = changed ] || die "previous files not kept"
[ -f "$C/newfile" ] || die "a file not in the backup was removed"
ok "--apply: files as backed up, the previous ones in $(basename "$pre"), others untouched"
[ "$(docker inspect -f '{{.State.Running}}' $P-agent-1)" = true ] || die "agent not started again"
ok "--apply: containers started again"

# 6. Retention: 2026-11-01 .. 2026-12-10 at 03:30, plus 2026-12-10 01:00;
# daily 3, weekly 2, monthly 2 -> 12-10 03:30, 12-09, 12-08 (days),
# 12-06 (ISO week 49), 11-30 (November).
D="$T/fixtures"
mkdir -p "$D"
for d in $(seq 0 39); do touch "$D/$(date -u -d "2026-11-01 + $d day" +%Y%m%d)T033000Z.tar.zst.age"; done
touch "$D/20261210T010000Z.tar.zst.age" "$D/notes.txt"
chmod -R a+rX "$D"
docker run --rm --network host --env-file "$S3ENV" -v "$D:/src:ro" --entrypoint rclone wagudesk-backup -q copy /src wgd:wgdtest/test/bkp
docker run --rm --network host --env-file "$CONF/s3.env" wagudesk-backup prune bkp 3 2 2 >/dev/null
left=$(R lsf wgd:wgdtest/test/bkp/ | LC_ALL=C sort | tr "\n" " ")
[ "$left" = "20261130T033000Z.tar.zst.age 20261206T033000Z.tar.zst.age 20261208T033000Z.tar.zst.age 20261209T033000Z.tar.zst.age 20261210T033000Z.tar.zst.age notes.txt " ] || die "retention: $left"
ok "retention: newest per day (3), ISO week (2), month (2); other files untouched"

echo "all $pass passed"
