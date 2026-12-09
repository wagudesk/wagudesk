# IronClaw, upstream's static musl release (no published image), checked
# against its .sha256. The home is a single-writer store: one container per
# customer, never scaled out.
FROM alpine:3.20

ARG IRONCLAW_VERSION=1.4.1
ADD --checksum=sha256:c27454b886a7a8f075d3ffdb99bd6f4d7caf488e034a29fde0983e26e596ffdb \
    https://github.com/nearai/ironclaw/releases/download/ironclaw-v${IRONCLAW_VERSION}/ironclaw-x86_64-unknown-linux-musl.tar.gz \
    /tmp/ironclaw.tar.gz

RUN apk add --no-cache ca-certificates curl tini \
 && tar -xzf /tmp/ironclaw.tar.gz -C /tmp \
 && install -m755 /tmp/ironclaw-x86_64-unknown-linux-musl/ironclaw /usr/local/bin/ironclaw \
 && rm -rf /tmp/ironclaw* \
 && adduser -D -u 1000 ironclaw

COPY entrypoint.sh /usr/local/bin/entrypoint.sh
USER ironclaw
ENV HOME=/home/ironclaw
# In the image, so a new home volume has it from the start: mcp-site mounts
# it (volume subpath, must exist) for the chat attachments.
RUN mkdir -p /home/ironclaw/workspace
EXPOSE 3000
ENTRYPOINT ["/sbin/tini", "--", "/usr/local/bin/entrypoint.sh"]
