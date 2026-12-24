#!/usr/bin/env bash
# wagudesk backups: one archive per team (customer), encrypted for that
# team's own age key (public part only here: $CONF/keys/<id>), to S3.
# Run by wagudesk-backup.service (timer, as root) or `wgd backup run`.
#
#   backup.sh [<id>...]      default: every team with a key in $CONF/keys
#
# $WGD_BACKUP_CONF (default /etc/wagudesk-backup, root 0700), written by
# `wgd backup install` (cp/src/backup.rs):
#   backup.conf   WGD_DIR, IMAGE, KEEP_DAILY, KEEP_WEEKLY, KEEP_MONTHLY
#   s3.env        rclone's S3 remote "wgd", BUCKET, PREFIX (docker env file)
#   keys/<id>     the team's age recipient(s)
#
# The archive (a tar, zstd, age): MANIFEST, postgres.dump (pg_dump -Fc of
# the stack's database: the agent's conversations), home.tar (the `attach`
# volume: the chat's images; the name is the archive format's), files.tar
# (customers/<id>/: repos work www ws mcp git persona gateway customer.env
# secrets.env). The pki volume is not in it (made again at start).
# One line per team in the journal: ok (object, size, time, pruned) or
# FAILED (step). Exit 1 if any team failed.
set -uo pipefail

CONF=${WGD_BACKUP_CONF:-/etc/wagudesk-backup}
# shellcheck source=/dev/null
. "$CONF/backup.conf"
: "${WGD_DIR:?}" "${IMAGE:=wagudesk-backup}" "${KEEP_DAILY:=14}" "${KEEP_WEEKLY:=8}" "${KEEP_MONTHLY:=12}"
FILES=(repos work www ws mcp git persona gateway customer.env secrets.env)

# Under systemd, errors at priority err (<3>) in the journal.
err() { if [ -n "${JOURNAL_STREAM:-}" ]; then echo "<3>$*"; else echo "$*" >&2; fi; }
tools() { docker run --rm -i --network host --env-file "$CONF/s3.env" -v "$CONF/keys:/keys:ro" "$IMAGE" "$@"; }
human() { numfmt --to=iec-i --suffix=B "$1" 2>/dev/null || echo "${1}B"; }

one() {
	local id=$1 c="$WGD_DIR/customers/$1" p="wagudesk-$1" st=$2 t0 ts name pg f
	local -a have=()
	t0=$(date +%s)
	ts=$(date -u +%Y%m%dT%H%M%SZ)
	name="$ts.tar.zst.age"
	[[ "$id" =~ ^[a-z0-9][a-z0-9-]{0,39}$ ]] || { err "backup $id: FAILED (bad id)"; return 1; }
	[ -d "$c" ] || { err "backup $id: FAILED (no $c)"; return 1; }
	[ -s "$CONF/keys/$id" ] || { err "backup $id: FAILED (no key $CONF/keys/$id)"; return 1; }

	pg=$(docker ps -q --filter "label=com.docker.compose.project=$p" --filter label=com.docker.compose.service=postgres)
	[ -n "$pg" ] || { err "backup $id: FAILED (postgres of $p not running)"; return 1; }
	# The database `wagudesk`; a stack not deployed since it was renamed
	# (stack/pg-rename.sh) still has the one its container was made with.
	docker exec "$pg" pg_dump -U wagudesk -d wagudesk -Fc >"$st/postgres.dump" 2>/dev/null \
		|| docker exec "$pg" sh -c 'pg_dump -U "$POSTGRES_USER" -d "$POSTGRES_DB" -Fc' >"$st/postgres.dump" \
		|| { err "backup $id: FAILED (pg_dump)"; return 1; }
	if docker volume inspect "${p}_attach" >/dev/null 2>&1; then
		docker run --rm --network none -v "${p}_attach:/v:ro" "$IMAGE" tar-out >"$st/home.tar" \
			|| { err "backup $id: FAILED (attach volume)"; return 1; }
	else
		tar -cf "$st/home.tar" -T /dev/null
	fi
	for f in "${FILES[@]}"; do [ -e "$c/$f" ] && have+=("$f"); done
	tar -C "$c" --numeric-owner -cf "$st/files.tar" "${have[@]}" \
		|| { err "backup $id: FAILED (files)"; return 1; }
	{
		echo "wagudesk backup"
		echo "customer=$id"
		echo "created=$ts"
		echo "host=$(hostname)"
		echo "files=${have[*]}"
		echo "postgres=$(docker exec "$pg" postgres --version 2>/dev/null)"
	} >"$st/MANIFEST"

	tar -C "$st" -cf - MANIFEST postgres.dump home.tar files.tar | tools put "$id" "$name" \
		|| { err "backup $id: FAILED (upload)"; return 1; }
	local size pruned
	size=$(tools list "$id" | awk -v n="$name" '$1 == n { print $2 }')
	[ -n "$size" ] || { err "backup $id: FAILED (not in the bucket after upload)"; return 1; }
	pruned=$(tools prune "$id" "$KEEP_DAILY" "$KEEP_WEEKLY" "$KEEP_MONTHLY") \
		|| { err "backup $id: uploaded $name, but FAILED (prune)"; return 1; }
	echo "backup $id: ok $name $(human "$size") in $(($(date +%s) - t0))s, $(tools list "$id" | wc -l) kept, $(echo -n "$pruned" | grep -c .) pruned"
}

ids=("$@")
if [ ${#ids[@]} -eq 0 ]; then
	for k in "$CONF"/keys/*; do [ -f "$k" ] && ids+=("$(basename "$k")"); done
fi
[ ${#ids[@]} -gt 0 ] || { err "backup: no team (no key in $CONF/keys)"; exit 1; }
docker image inspect "$IMAGE" >/dev/null 2>&1 || { err "backup: no image $IMAGE (wgd backup install)"; exit 1; }
fail=0
# A staging directory per team (0700; the plain dump and tars), removed
# after it, and on an interruption.
st=
trap '[ -z "$st" ] || rm -rf "$st"' EXIT
for id in "${ids[@]}"; do
	st=$(mktemp -d /var/tmp/wagudesk-backup.XXXXXX) && chmod 700 "$st" || { err "backup $id: FAILED (staging directory)"; fail=1; continue; }
	one "$id" "$st" || fail=1
	rm -rf "$st"; st=
done
exit $fail
