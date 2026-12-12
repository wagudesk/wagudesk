# vm-runner (runner/runner.mjs, docs/BACKGROUND.md §6): the code workspace's
# machine on the server, unkernel under Bun. Built from the repository's
# root (stack/shards.toml [other.vm-runner]): the runner and the browser
# frame's operations (agent/vm-web/ops.js), nothing else
# (runner/Dockerfile.dockerignore). The VM's image is not in here: the
# runner fetches the agent's at start (/vm/alpine-dev.erofs) into /data.
FROM oven/bun:1.3.13-alpine
WORKDIR /app
COPY runner/package.json runner/bun.lock ./
RUN bun install --frozen-lockfile --production && rm -rf /root/.bun/install/cache
COPY runner/runner.mjs ./
COPY agent/vm-web/ops.js ./ops.js
RUN mkdir /data && chown bun:bun /data
USER bun
ENV RUNNER_DATA=/data
VOLUME /data
CMD ["bun", "runner.mjs"]
