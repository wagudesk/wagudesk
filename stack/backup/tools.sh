#!/usr/bin/env bash
# wgd-backup-tools (the wagudesk-backup image's entrypoint): the S3 side
# of the backups, with rclone configured by the environment (remote "wgd":
# RCLONE_CONFIG_WGD_*), BUCKET and PREFIX. Objects:
#   <bucket>/<prefix>/<id>/<UTC YYYYMMDDTHHMMSSZ>.tar.zst.age
#
#   put <id> <name>     stdin (a plain tar) -> zstd -> age (recipients
#                       /keys/<id>) -> the object; nothing on disk
#   list <id>           "<name> <bytes>" per backup, oldest first
#   get <id> <name>     the object (encrypted) on stdout
#   prune <id> <daily> <weekly> <monthly>
#                       keeps the newest backup of each of the last <daily>
#                       days, <weekly> ISO weeks and <monthly> months (and
#                       always the newest); deletes the others, prints them
#   tar-out | tar-in    a volume mounted at /v to stdout / from stdin
#                       (tar-in empties it first)
set -euo pipefail

die() { echo "wgd-backup-tools: $*" >&2; exit 2; }
valid_id() { [[ "$1" =~ ^[a-z0-9][a-z0-9-]{0,39}$ ]] || die "bad id: $1"; }
valid_name() { [[ "$1" =~ ^[0-9]{8}T[0-9]{6}Z\.tar\.zst\.age$ ]] || die "bad name: $1"; }
dir() { echo "wgd:${BUCKET:?BUCKET unset}/${PREFIX:+$PREFIX/}$1"; }
# Only our own objects (a stray file in the folder is never pruned).
names() { rclone lsf --files-only "$(dir "$1")" 2>/dev/null | grep -E '^[0-9]{8}T[0-9]{6}Z\.tar\.zst\.age$' | sort || true; }

cmd=${1:-}; shift || true
case "$cmd" in
put)
	valid_id "$1"; valid_name "$2"
	[ -s "/keys/$1" ] || die "no recipients /keys/$1"
	zstd -q -T0 -10 | age -R "/keys/$1" | rclone rcat -q --s3-chunk-size 16M "$(dir "$1")/$2"
	;;
list)
	valid_id "$1"
	rclone lsf --files-only --format ps --separator ' ' "$(dir "$1")" 2>/dev/null \
		| grep -E '^[0-9]{8}T[0-9]{6}Z\.tar\.zst\.age ' | sort || true
	;;
get)
	valid_id "$1"; valid_name "$2"
	rclone cat "$(dir "$1")/$2"
	;;
prune)
	valid_id "$1"
	d=${2:?daily}; w=${3:?weekly}; m=${4:?monthly}
	all=$(names "$1")
	[ -n "$all" ] || exit 0
	# newest first: "<name> <day> <ISO week> <month>"
	doomed=$(echo "$all" | sort -r | while read -r n; do
		day="${n:0:4}-${n:4:2}-${n:6:2}"
		echo "$n $day $(date -u -d "$day" +%G-W%V) ${day:0:7}"
	done | awk -v d="$d" -v w="$w" -v m="$m" '
		{ k = (NR == 1)
		  if (!($2 in D) && nd < d) { D[$2] = 1; nd++; k = 1 }
		  if (!($3 in W) && nw < w) { W[$3] = 1; nw++; k = 1 }
		  if (!($4 in M) && nm < m) { M[$4] = 1; nm++; k = 1 }
		  # a day/week/month already counted: only its newest is kept
		  if (!k) print $1 }')
	for n in $doomed; do
		rclone deletefile "$(dir "$1")/$n"
		echo "$n"
	done
	;;
tar-out)
	tar -C /v --numeric-owner -cf - .
	;;
tar-in)
	find /v -mindepth 1 -delete
	tar -C /v --numeric-owner -xpf -
	;;
*)
	die "usage: put|list|get|prune|tar-out|tar-in"
	;;
esac
