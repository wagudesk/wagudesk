# wagudesk-backup: the backups' tools (age, zstd, rclone, tar), so nothing
# is installed on the host. Used by backup.sh and restore.sh on the server,
# and by `wgd backup list|restore` on the operator's machine (cp/src/backup.rs).
FROM alpine:3.20
RUN apk add --no-cache age zstd rclone tar coreutils bash ca-certificates
# rclone: settings from the environment only (RCLONE_CONFIG_WGD_*).
RUN touch /etc/rclone.conf
ENV RCLONE_CONFIG=/etc/rclone.conf
COPY tools.sh /usr/local/bin/wgd-backup-tools
ENTRYPOINT ["/usr/local/bin/wgd-backup-tools"]
