#!/usr/bin/env bash
# Put a team's backup back in place: `wgd backup restore <id> <backup>
# --apply [--remote]` decrypts it on the operator's machine and streams the
# plain archive (MANIFEST, postgres.dump, home.tar, files.tar) to this
# script's stdin (on the server over SSH, as root). The key never leaves
# the operator's machine.
#
#   WGD_DIR=<dir> [IMAGE=wagudesk-backup] restore.sh <id>  < archive.tar
#
# 1. checks the archive is this team's; 2. stops the team's containers but
# Postgres; 3. pg_restore (--clean, one transaction); 4. the `attach`
# volume (the chat's images, home.tar) emptied and filled; 5. customers/<id>/'s files: the current ones moved
# to customers/<id>/.pre-restore-<UTC time>/ (kept, to compare or undo),
# then the archive's; 6. the containers started again.
set -euo pipefail

id=${1:?usage: restore.sh <id> < archive.tar}
[[ "$id" =~ ^[a-z0-9][a-z0-9-]{0,39}$ ]] || { echo "bad id: $id" >&2; exit 2; }
: "${WGD_DIR:?}" "${IMAGE:=wagudesk-backup}"
c="$WGD_DIR/customers/$id"
p="wagudesk-$id"
[ -d "$c" ] || { echo "no $c" >&2; exit 1; }
docker image inspect "$IMAGE" >/dev/null 2>&1 || { echo "no image $IMAGE" >&2; exit 1; }

st=$(mktemp -d /var/tmp/wagudesk-restore.XXXXXX)
chmod 700 "$st"
trap 'rm -rf "$st"' EXIT
tar -C "$st" -xf -
for f in MANIFEST postgres.dump home.tar files.tar; do
	[ -f "$st/$f" ] || { echo "not a wagudesk backup (no $f)" >&2; exit 1; }
done
grep -qx "customer=$id" "$st/MANIFEST" || { echo "this backup is not $id's: $(grep ^customer= "$st/MANIFEST")" >&2; exit 1; }
echo "restore $id: $(grep ^created= "$st/MANIFEST")"

pg=$(docker ps -q --filter "label=com.docker.compose.project=$p" --filter label=com.docker.compose.service=postgres)
[ -n "$pg" ] || { echo "postgres of $p not running (start the stack first)" >&2; exit 1; }
mapfile -t others < <(docker ps -q --filter "label=com.docker.compose.project=$p" | grep -vx "$pg" || true)
restart() { [ ${#others[@]} -eq 0 ] || docker start "${others[@]}" >/dev/null; }
trap 'restart; rm -rf "$st"' EXIT
if [ ${#others[@]} -gt 0 ]; then
	echo "restore $id: stopping ${#others[@]} containers (not postgres)"
	docker stop "${others[@]}" >/dev/null
fi

# Into a new database, then swapped: the current one is kept as
# wagudesk_pre_restore_<time> (nothing lost if the restore fails half-way;
# objects made after the backup do not stay). Dumps taken before the
# database was renamed (stack/pg-rename.sh) restore the same (--no-owner).
now=$(date -u +%Y%m%dT%H%M%SZ)
old="wagudesk_pre_restore_${now,,}"
sql() { docker exec -i "$pg" psql -U wagudesk -d postgres -qtAX -v ON_ERROR_STOP=1 "$@"; }
[ "$(sql -c "select 1 from pg_database where datname = 'wagudesk'" 2>/dev/null)" = 1 ] \
	|| { echo "no database wagudesk in $p (the next wgd deploy renames it: deploy first)" >&2; exit 1; }
echo "restore $id: database (the current one kept as $old)"
sql -c "DROP DATABASE IF EXISTS wagudesk_restore" -c "CREATE DATABASE wagudesk_restore OWNER wagudesk"
docker exec -i "$pg" pg_restore -U wagudesk -d wagudesk_restore --no-owner --single-transaction --exit-on-error <"$st/postgres.dump"
sql -c "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = 'wagudesk' AND pid <> pg_backend_pid()" >/dev/null
sql -c "ALTER DATABASE wagudesk RENAME TO \"$old\"" -c "ALTER DATABASE wagudesk_restore RENAME TO wagudesk"

if docker volume inspect "${p}_attach" >/dev/null 2>&1; then
	echo "restore $id: attach volume"
	docker run --rm -i --network none -v "${p}_attach:/v" "$IMAGE" tar-in <"$st/home.tar"
fi

keep="$c/.pre-restore-$(date -u +%Y%m%dT%H%M%SZ)"
mkdir -m 700 "$keep"
while read -r f; do
	f=${f%/}
	case "$f" in */*|""|.|..) continue ;; esac
	[ -e "$c/$f" ] && mv "$c/$f" "$keep/"
done < <(tar -tf "$st/files.tar" | cut -d/ -f1 | sort -u)
tar -C "$c" --numeric-owner -xpf "$st/files.tar"
echo "restore $id: files (the previous ones: $keep)"
echo "restore $id: done"
