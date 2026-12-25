#!/usr/bin/env bash
# The one place that knows how to run each test suite (docs/PROJECT.md §13),
# from a clean checkout on a Linux machine with nix (and Docker for
# vm-runner's image): the CI runner (.github/workflows/ci.yml) and a
# developer run the same thing.
#
#   scripts/ci.sh [suite...]      default: all, in this order
#   scripts/ci.sh --list
#
# Suites: cargo ui cp git-mcp vm-runner auth-logout auth-password
# admin-page team-page site-tools shot agent. What a suite needs is built
# first, once (debug binaries, ui/build, the node packages). Each suite's
# full output goes to $CI_LOGS/<suite>.log; one line per suite here, a
# summary at the end; the exit code is non-zero when any suite failed.
#
# env (all optional):
#   CI_CACHE   cache of tools kept between runs (default ~/.cache/wagudesk-ci):
#              puppeteer-core (pinned below), vm-runner's VM image
#   CI_LOGS    where the logs go (default target/ci-logs)
#   CHROMIUM   a Chromium binary (default: nixpkgs#chromium, the flake's nixpkgs)
#   PUPPETEER  puppeteer-core.js (default: puppeteer-core@$PUPPETEER_VERSION in CI_CACHE)
#   VM_IMAGE   vm-runner's alpine-dev.erofs (default: built from
#              build/Dockerfile --target vm-disk, as tests/vm-runner.mjs says)
#   WORKSPACE  site-tools' workspace clone (default: a git repository made
#              from template/workspace)
set -uo pipefail
cd "$(dirname "$0")/.." || exit 2
ROOT=$PWD
ALL="cargo ui cp git-mcp vm-runner auth-logout auth-password admin-page team-page site-tools shot agent"
PUPPETEER_VERSION=24.43.1
CACHE=${CI_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/wagudesk-ci}
LOGS=${CI_LOGS:-$ROOT/target/ci-logs}

if [ "${1:-}" = --list ]; then echo "$ALL"; exit 0; fi
SUITES=${*:-$ALL}
for s in $SUITES; do
  case " $ALL " in *" $s "*) ;; *) echo "unknown suite: $s (scripts/ci.sh --list)" >&2; exit 2;; esac
done
mkdir -p "$CACHE" "$LOGS/shots"
unset LD_LIBRARY_PATH
# Tools from the flake's own nixpkgs (flake.lock), not the machine's registry.
nixsh() { nix shell --inputs-from "$ROOT" "$@"; }
dev() { nix develop "$ROOT" -c "$@"; }

# ---------- what the suites need, built once ----------
declare -A STEP  # a step done (ok) or failed (bad): not tried twice
step() { case ${STEP[$1]:-} in ok) return 0;; bad) return 1;; esac; if "do_$1"; then STEP[$1]=ok; else STEP[$1]=bad; return 1; fi; }
for f in build ui_deps ui runner_deps chromium puppeteer vm_image workspace; do eval "need_$f() { step $f; }"; done

do_build() {
  echo "-- cargo build (debug)"
  dev cargo build >"$LOGS/build.log" 2>&1 || { echo "cargo build FAILED (see $LOGS/build.log)"; tail -20 "$LOGS/build.log"; return 1; }
}
do_ui_deps() {
  echo "-- ui packages (bun install --frozen-lockfile)"
  (cd ui && nixsh nixpkgs#bun -c bun install --frozen-lockfile) >"$LOGS/ui-deps.log" 2>&1 || { echo "ui packages FAILED"; tail -20 "$LOGS/ui-deps.log"; return 1; }
}
do_ui() {
  need_ui_deps || return 1
  echo "-- ui build (chat, auth pages)"
  (cd ui && nixsh nixpkgs#nodejs -c npm run build && nixsh nixpkgs#nodejs -c npm run build:auth) >"$LOGS/ui-build.log" 2>&1 \
    || { echo "ui build FAILED"; tail -20 "$LOGS/ui-build.log"; return 1; }
}
do_runner_deps() {
  echo "-- runner packages (bun install --frozen-lockfile)"
  (cd runner && nixsh nixpkgs#bun -c bun install --frozen-lockfile) >"$LOGS/runner-deps.log" 2>&1 || { echo "runner packages FAILED"; tail -20 "$LOGS/runner-deps.log"; return 1; }
}
do_chromium() {
  if [ -z "${CHROMIUM:-}" ]; then
    local out; out=$(nix build --no-link --print-out-paths --inputs-from "$ROOT" nixpkgs#chromium 2>"$LOGS/chromium.log") || { echo "chromium FAILED"; tail -5 "$LOGS/chromium.log"; return 1; }
    CHROMIUM=$out/bin/chromium
  fi
  export CHROMIUM
}
do_puppeteer() {
  need_chromium || return 1
  if [ -z "${PUPPETEER:-}" ]; then
    local d=$CACHE/puppeteer-core-$PUPPETEER_VERSION
    PUPPETEER=$d/node_modules/puppeteer-core/lib/esm/puppeteer/puppeteer-core.js
    if [ ! -f "$PUPPETEER" ]; then
      echo "-- puppeteer-core@$PUPPETEER_VERSION into $d"
      mkdir -p "$d" && nixsh nixpkgs#nodejs -c npm install --prefix "$d" --no-save --no-audit --no-fund --ignore-scripts "puppeteer-core@$PUPPETEER_VERSION" >"$LOGS/puppeteer.log" 2>&1 \
        || { echo "puppeteer-core FAILED"; tail -5 "$LOGS/puppeteer.log"; return 1; }
    fi
  fi
  export PUPPETEER
}
# vm-runner's VM image: the agent image's /srv/vm/alpine-dev.erofs, i.e. the
# vm-disk stage of build/Dockerfile (Docker's cache keeps it cheap).
do_vm_image() {
  if [ -z "${VM_IMAGE:-}" ]; then
    echo "-- vm-runner image (build/Dockerfile --target vm-disk)"
    mkdir -p "$CACHE/empty"
    {
      docker build -q --target vm-disk -t wagudesk-ci/vm-disk -f build/Dockerfile "$CACHE/empty" &&
      id=$(docker create wagudesk-ci/vm-disk /bin/true) &&
      docker cp "$id:/alpine-dev.erofs" "$CACHE/alpine-dev.erofs.new" && docker rm "$id" >/dev/null &&
      mv "$CACHE/alpine-dev.erofs.new" "$CACHE/alpine-dev.erofs"
    } >"$LOGS/vm-image.log" 2>&1 || { echo "vm image FAILED"; tail -10 "$LOGS/vm-image.log"; return 1; }
    VM_IMAGE=$CACHE/alpine-dev.erofs
  fi
  export VM_IMAGE
}
# site-tools works on a workspace clone: template/workspace with the pages
# the test reads and edits (tests/fixtures/site-tools), as a repository.
do_workspace() {
  if [ -z "${WORKSPACE:-}" ]; then
    WORKSPACE=$(mktemp -d)/ws
    trap 'rm -rf "$(dirname "$WORKSPACE")"' EXIT
    mkdir -p "$WORKSPACE" && cp -a template/workspace/. "$WORKSPACE/" && cp -a tests/fixtures/site-tools/. "$WORKSPACE/" &&
      nixsh nixpkgs#git -c sh -c "cd '$WORKSPACE' && git init -q -b main && git add -A && \
        git -c user.name=ci -c user.email=ci@wagudesk.invalid commit -qm 'template/workspace'" || { echo "workspace FAILED"; return 1; }
  fi
}

# ---------- the suites ----------
# Each: what it needs (once), then the run; all of it into its log.
run_suite() {
  local s=$1
  case $s in
    cargo) need_build || return 1
      dev cargo test ;;
    ui) need_ui ;;
    cp) need_build || return 1
      nixsh nixpkgs#nodejs nixpkgs#age nixpkgs#rsync nixpkgs#git nixpkgs#curl -c node tests/cp.mjs ;;
    git-mcp) need_build || return 1
      MCP_GIT_BIN=$ROOT/target/debug/mcp-git nixsh nixpkgs#nodejs nixpkgs#git -c node tests/git-mcp.mjs ;;
    vm-runner) { need_build && need_runner_deps && need_vm_image; } || return 1
      nixsh nixpkgs#nodejs nixpkgs#postgresql nixpkgs#bun -c node tests/vm-runner.mjs ;;
    auth-logout) { need_build && need_ui; } || return 1
      nixsh nixpkgs#nodejs -c node tests/auth-logout.mjs ;;
    auth-password) need_build || return 1
      nixsh nixpkgs#nodejs -c node tests/auth-password.mjs ;;
    admin-page|team-page) { need_build && need_ui && need_puppeteer; } || return 1
      SHOTS=$LOGS/shots nixsh nixpkgs#nodejs -c node "tests/$s.mjs" ;;
    site-tools) { need_build && need_chromium && need_workspace; } || return 1
      dev nix shell --inputs-from "$ROOT" nixpkgs#nodejs nixpkgs#openssl nixpkgs#jq nixpkgs#curl -c \
        bash tests/site-tools.sh "$WORKSPACE" target/debug/mcp-site target/debug/mcp-git ;;
    shot) { need_build && need_chromium; } || return 1
      nixsh nixpkgs#nodejs nixpkgs#openssl -c timeout 300 node tests/shot.mjs ;;
    agent) { need_build && need_ui && need_puppeteer; } || return 1
      WGD_AGENT_BIN=target/debug/wgd-agent AGENT_UI_DIR=ui/build SHOTS=$LOGS/shots OPEN_PAUSE_MS=${OPEN_PAUSE_MS:-3000} \
        nixsh nixpkgs#nodejs nixpkgs#postgresql nixpkgs#jq nixpkgs#curl -c node tests/agent.mjs ;;
  esac
}

# The suite's own count, from its last lines.
counts() {
  case $1 in
    cargo) awk '/^test result:/ { p += $4; f += $6 } END { if (p + f) printf "%d passed, %d failed", p, f }' "$2" ;;
    ui) echo "chat and auth pages built" ;;
    site-tools) grep -E "all checks passed|check\(s\) failed" "$2" | tail -1 ;;
    *) grep -E "[0-9]+ passed, [0-9]+ failed|[0-9]+/[0-9]+ passed" "$2" | tail -1 | grep -oE "[0-9]+ passed, [0-9]+ failed|[0-9]+/[0-9]+ passed" ;;
  esac
}

failed=()
summary=()
for s in $SUITES; do
  start=$(date +%s)
  log=$LOGS/$s.log
  echo "== $s"
  run_suite "$s" >"$log" 2>&1
  code=$?
  secs=$(( $(date +%s) - start ))
  n=$(counts "$s" "$log")
  if [ $code = 0 ]; then
    line="PASS $s: ${n:-ok} (${secs}s)"
  else
    line="FAIL $s: ${n:-exit $code} (${secs}s, $log)"
    failed+=("$s")
    grep -E "FAIL|panicked|error(\[|:)" "$log" | head -15 | cut -c1-300
    tail -3 "$log" | cut -c1-300
  fi
  echo "$line"
  summary+=("$line")
done
echo
echo "== summary"
printf '%s\n' "${summary[@]}"
if [ ${#failed[@]} -gt 0 ]; then echo "failed: ${failed[*]}"; exit 1; fi
echo "all passed"
