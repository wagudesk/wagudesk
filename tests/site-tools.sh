#!/usr/bin/env bash
# mcp-site (site editor) with mcp-git (the code) end to end, without a stack:
#   tests/site-tools.sh <workspace clone> [mcp-site binary] [mcp-git binary]
# Runs both binaries (cargo build --release in mcp/site and mcp/git): mcp-git
# seeds its bare workspace repository from a throwaway copy of the clone (no
# remote: commits stay local, which the tools report), with mcp-site as the
# repository's check; then drives the tools over MCP Streamable HTTP as an
# admin and a member: overview, read, start, edit, piece_upsert, preview
# (Hugo), member publish refused, admin publish (merge, live release, current
# symlink), discard; design changes through mcp-git's tools (checked: a
# change that breaks the build is refused), the Hugo lock, rights, history,
# revert, batches; several sites (a second one, boutique, from cp/site-basic:
# a proposal per site, its own live folder, the check keeps a proposal on
# its site, a site removed on main); photos (GitHub #29, #2): photo_upload
# of a chat attachment into a proposal, image_read of a site photo and of a
# web address (a fake vision model and web server, node); page_screenshot
# (issue #3) through wgd-shot when CHROMIUM=<chromium> is set (SHOT_BIN, by
# default beside mcp-site; openssl for the fake live site). Needs hugo, git,
# jq, curl, node.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
src=$(cd "${1:?workspace clone}" && pwd)
bin=${2:-$here/target/release/mcp-site}
gbin=${3:-$here/target/release/mcp-git}
t=$(mktemp -d)
trap 'kill $pid $gpid $fpid 2>/dev/null || true; rm -rf "$t"' EXIT

# A fake vision model (answers "VU <mime> <bytes>") and web server (images,
# a page, a 404, an image too large), for image_read.
cat >"$t/fake.mjs" <<'JS'
import http from 'node:http'
const png = Buffer.concat([Buffer.from('89504e470d0a1a0a', 'hex'), Buffer.alloc(64, 7)])
const s = http.createServer((req, res) => {
  let body = ''
  req.on('data', (d) => { body += d })
  req.on('end', () => {
    if (req.method === 'POST' && req.url === '/v1/chat/completions') {
      const url = JSON.parse(body).messages[1].content[1].image_url.url
      const [, mime, data] = /^data:([^;]+);base64,(.*)$/.exec(url)
      res.writeHead(200, { 'Content-Type': 'application/json' })
      return res.end(JSON.stringify({ choices: [{ message: { content: `VU ${mime} ${Buffer.from(data, 'base64').length}` } }] }))
    }
    // A team's own images provider (VISION_PROVIDER): OpenAI-compatible
    // (Bearer team-oai-key) and Anthropic Messages (x-api-key team-anth-key);
    // a wrong key is echoed back in the error, as some providers do.
    if (req.method === 'POST' && req.url === '/oai/v1/chat/completions') {
      if (req.headers.authorization !== 'Bearer team-oai-key') { res.writeHead(401, { 'Content-Type': 'application/json' }); return res.end(JSON.stringify({ error: { message: `bad key ${req.headers.authorization}` } })) }
      const b = JSON.parse(body), url = b.messages[1].content[1].image_url.url
      const [, mime, data] = /^data:([^;]+);base64,(.*)$/.exec(url)
      res.writeHead(200, { 'Content-Type': 'application/json' })
      return res.end(JSON.stringify({ choices: [{ message: { content: `VUO ${b.model} ${mime} ${Buffer.from(data, 'base64').length}` } }] }))
    }
    if (req.method === 'POST' && req.url === '/anth/v1/messages') {
      if (req.headers['x-api-key'] !== 'team-anth-key' || req.headers['anthropic-version'] !== '2023-06-01') { res.writeHead(401, { 'Content-Type': 'application/json' }); return res.end(JSON.stringify({ type: 'error', error: { type: 'authentication_error', message: `invalid x-api-key ${req.headers['x-api-key']}` } })) }
      const b = JSON.parse(body), img = b.messages[0].content.find((c) => c.type === 'image')
      res.writeHead(200, { 'Content-Type': 'application/json' })
      return res.end(JSON.stringify({ type: 'message', role: 'assistant', content: [{ type: 'text', text: `VUA ${b.model} ${img.source.media_type} ${Buffer.from(img.source.data, 'base64').length}` }] }))
    }
    if (req.url === '/img.png') { res.writeHead(200, { 'Content-Type': 'image/png' }); return res.end(png) }
    if (req.url === '/moved') { res.writeHead(302, { Location: '/img.png' }); return res.end() }
    if (req.url === '/page.html') { res.writeHead(200, { 'Content-Type': 'text/html' }); return res.end('<img src="/img.png">') }
    if (req.url === '/big.jpg') { res.writeHead(200, { 'Content-Type': 'image/jpeg' }); return res.end(Buffer.concat([Buffer.from('ffd8ffe0', 'hex'), Buffer.alloc(11 << 20)])) }
    res.writeHead(404); res.end()
  })
})
s.listen(0, '127.0.0.1', () => console.log(s.address().port))
JS
node "$t/fake.mjs" >"$t/fake.port" &
fpid=$!
for _ in $(seq 50); do [ -s "$t/fake.port" ] && break; sleep 0.1; done
fport=$(cat "$t/fake.port")
# Chat attachments as wgd-agent keeps them (files.rs): dana's thread.
TH=$(cat /proc/sys/kernel/random/uuid)
AT="$t/attach/tenants/wgd/users/dana/attachments/$TH"
mkdir -p "$AT"
{ printf '\xff\xd8\xff\xe0'; head -c 3000 /dev/urandom; } >"$AT/1a2b3c4d-Bague_Louise.jpg"
{ printf '\x89PNG\r\n\x1a\n'; head -c 500 /dev/urandom; } >"$AT/5e6f7a8b-capture.png"
printf '<svg xmlns="http://www.w3.org/2000/svg"></svg>' >"$AT/0a0b0c0d-faux.jpg"
{ printf '\x00\x00\x00\x18ftypheic'; head -c 100 /dev/urandom; } >"$AT/0e0f1011-iphone.heic"
{ printf '\xff\xd8\xff\xe0'; head -c $((6 << 20)) /dev/zero; } >"$AT/12131415-lourde.jpg"

git clone -q "$src" "$t/seed"
# A second site, as `wgd site <id> add boutique` makes it.
mkdir -p "$t/seed/sites/boutique" && cp -r "$here/cp/site-basic/." "$t/seed/sites/boutique/"
grep -rl '{{SITE_TITLE}}' "$t/seed/sites/boutique" | xargs sed -i 's/{{SITE_TITLE}}/Boutique test/'
git -C "$t/seed" add -A sites && git -C "$t/seed" -c user.name=t -c user.email=t@t commit -qm "site boutique added"
mkdir -p "$t/work" "$t/www" "$t/etc" "$t/hooks"
A="wmcp_test_admin_$RANDOM$RANDOM"; M="wmcp_test_member_$RANDOM$RANDOM"
h() { printf '%s' "$1" | sha256sum | cut -d' ' -f1; }
cat >"$t/etc/users.json" <<JSON
[{"sha256":"$(h "$A")","login":"aline","email":"aline@example.test","role":"admin"},
 {"sha256":"$(h "$M")","login":"dana","email":"dana@example.test","role":"member"}]
JSON
port=$((20000 + RANDOM % 20000)); gport=$((port + 1))
KEY=$(head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \n')
cat >"$t/etc/git.json" <<JSON
{"repos":[{"name":"workspace","branches":"wagu/*","writers":"all","check":"http://127.0.0.1:$port/internal/check",
  "check_path":"sites","seed":"$t/seed","description":"The website"}]}
JSON
G=$t/repos/workspace.git
LISTEN=127.0.0.1:$gport GIT_CONFIG_FILE=$t/etc/git.json MCP_USERS_FILE=$t/etc/users.json REPOS_DIR=$t/repos INTERNAL_KEY=$KEY RUST_LOG=warn \
  "$gbin" &
gpid=$!
LISTEN=127.0.0.1:$port MCP_USERS_FILE=$t/etc/users.json WORK_DIR=$t/work WWW_DIR=$t/www GIT_URL=http://127.0.0.1:$gport INTERNAL_KEY=$KEY \
  HUGO_LOCK=$here/mcp/site/hugo-lock.toml SITE_URL=https://site.test/ PREVIEW_URL=https://preview.test/ RUST_LOG=warn \
  ATTACH_ROOT=$t/attach LLM_API_KEY=test-key LLM_BASE_URL=http://127.0.0.1:$fport/v1 VISION_MODEL=fake IMAGE_FETCH_ALLOW_PRIVATE=1 \
  "$bin" &
pid=$!
for _ in $(seq 50); do curl -sf "http://127.0.0.1:$port/health" >/dev/null && curl -sf "http://127.0.0.1:$gport/health" >/dev/null && break; sleep 0.1; done

session() { # $1 url, $2 bearer -> session id
  local s
  s=$(curl -s -D - -o /dev/null -H "Authorization: Bearer $2" -H 'Content-Type: application/json' \
    -H 'Accept: application/json, text/event-stream' \
    -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}' "$1" |
    tr -d '\r' | awk -F': ' 'tolower($1)=="mcp-session-id"{print $2}')
  curl -s -o /dev/null -H "Authorization: Bearer $2" -H "Mcp-Session-Id: $s" -H 'Content-Type: application/json' \
    -H 'Accept: application/json, text/event-stream' -d '{"jsonrpc":"2.0","method":"notifications/initialized"}' "$1"
  echo "$s"
}
U="http://127.0.0.1:$port/mcp"; GU="http://127.0.0.1:$gport/mcp"
SA=$(session "$U" "$A"); SM=$(session "$U" "$M"); GA=$(session "$GU" "$A"); GM=$(session "$GU" "$M")
n=10
# call admin|member <tool> <args>: the site server; gcall: the git server.
rpc() { # $1 url, $2 bearer, $3 session, $4 tool, $5 args
  n=$((n + 1))
  curl -s -H "Authorization: Bearer $2" -H "Mcp-Session-Id: $3" -H 'Content-Type: application/json' \
    -H 'Accept: application/json, text/event-stream' \
    -d "$(jq -nc --arg t "$4" --argjson a "$5" --argjson id $n '{jsonrpc:"2.0",id:$id,method:"tools/call",params:{name:$t,arguments:$a}}')" "$1" |
    sed -n 's/^data: //p' | jq -c '{isError: (.result.isError // false), text: ([.result.content[]?.text] | join("")), error: .error.message}'
}
call() { if [ "$1" = admin ]; then rpc "$U" "$A" "$SA" "$2" "$3"; else rpc "$U" "$M" "$SM" "$2" "$3"; fi; }
gcall() { # as call, arguments get repo "workspace"
  local a; a=$(echo "$3" | jq -c '. + {repo:"workspace"}')
  if [ "$1" = admin ]; then rpc "$GU" "$A" "$GA" "$2" "$a"; else rpc "$GU" "$M" "$GM" "$2" "$a"; fi
}
fails=0
check() { # $1 name, $2 result, $3 jq condition on it
  if echo "$2" | jq -e "$3" >/dev/null; then echo "ok   $1"; else echo "FAIL $1: $2"; fails=$((fails + 1)); fi
}
text() { echo "$1" | jq -r .text; }
show() { git -C "$G" show "$1"; } # <rev>:<path> in the bare repository

r=$(call admin site_overview '{}'); check "overview lists pages" "$r" '.text | test("a-propos.md")'
r=$(call admin site_read '{"path":"creations/bague-en-or/louise"}'); check "read a piece" "$r" '.text | test("price:")'
r=$(call admin site_read '{"path":"../../etc/passwd"}'); check "read refuses .." "$r" '.isError'
r=$(call admin page_edit '{"proposal":"nope","path":"a-propos.md","set":{"lead":"x"}}'); check "unknown proposal" "$r" '.isError'

r=$(call member proposal_start '{"title":"Prix de Louise et nouveau collier"}'); check "member starts a proposal" "$r" '.isError | not'
P=$(text "$r" | sed -n 's/^proposal `\([^`]*\)`.*/\1/p'); echo "     proposal: $P"
r=$(call member piece_upsert "$(jq -nc --arg p "$P" '{proposal:$p,collection:"bague-en-or",slug:"louise",set:{price:690},summary:"Louise passe à 690 CHF"}')")
check "piece_upsert changes a price" "$r" '.text | test("price: 690")'
r=$(call member piece_upsert "$(jq -nc --arg p "$P" '{proposal:$p,collection:"collier",slug:"perle-de-pluie",set:{title:"Perle de pluie",price:420.0,materials:"Argent 925",weight:50},body:"Un collier tout en douceur."}')")
check "piece_upsert creates a piece (420.0 -> 420)" "$r" '(.text | test("created")) and (.text | test("price: 420\n"))'
r=$(call member piece_upsert "$(jq -nc --arg p "$P" '{proposal:$p,collection:"bague-en-or",slug:"louise",set:{price:"690 CHF"}}')")
check "price must be a number" "$r" '.isError'
r=$(call member page_edit "$(jq -nc --arg p "$P" '{proposal:$p,path:"a-propos.md",set:"{\"lead\":\"Deux orfèvres, un atelier.\"}"}')")
check "page_edit with set as a JSON string" "$r" '.text | test("Deux orfèvres")'
r=$(call member piece_upsert "$(jq -nc --arg p "$P" '{proposal:$p,collection:"..",slug:"x",set:{title:"x"}}')")
check "piece_upsert refuses a .. collection" "$r" '.isError'
r=$(call member piece_upsert '{"proposal":"../../etc","collection":"collier","slug":"x","set":{"title":"x"}}')
check "piece_upsert refuses an unknown proposal" "$r" '.isError and (.text | test("unknown proposal"))'
r=$(call member page_edit "$(jq -nc --arg p "$P" '{proposal:$p,path:"../../../../.git/config",set:{title:"x"},create:true}')")
check "page_edit stays inside content/" "$r" '.isError'
r=$(call member page_edit "$(jq -nc --arg p "$P" '{proposal:$p,path:"nouvelle-page.md",set:{lead:"x"}}')")
check "page_edit refuses a missing page without create" "$r" '.isError'
r=$(call admin site_read '{"path":"creations/bague-en-or/louise"}'); check "live site unchanged" "$r" '.text | test("price: 640")'

r=$(call member proposal_preview "$(jq -nc --arg p "$P" '{proposal:$p}')"); check "preview builds" "$r" '.text | test("https://preview.test/[0-9a-f]{32}/")'
tok=$(text "$r" | grep -o 'https://preview.test/[0-9a-f]*/' | head -1 | cut -d/ -f4)
check "preview has the new piece" "{}" "$(test -f "$t/www/preview/$tok/creations/collier/perle-de-pluie/index.html" && echo true || echo false)"
check "preview built for the host root (links as live)" "{}" "$(grep -q 'href=/creations/' "$t/www/preview/$tok/index.html" && ! grep -q "/$tok/" "$t/www/preview/$tok/index.html" && echo true || echo false)"

r=$(call member proposal_publish "$(jq -nc --arg p "$P" '{proposal:$p}')"); check "member cannot publish" "$r" '.isError and (.text | test("not an admin"))'
r=$(call admin proposal_publish "$(jq -nc --arg p "$P" '{proposal:$p}')"); check "admin publishes" "$r" '(.isError | not) and (.text | test("local only"))'
check "live current -> release with the change" "{}" "$(grep -q 690 "$t/www/live/current/creations/bague-en-or/louise/index.html" && echo true || echo false)"
check "locked build keeps the site config (lang fr-CH, no taxonomies)" "{}" "$(grep -q "lang=fr-CH" "$t/www/live/current/index.html" && [ ! -d "$t/www/live/current/tags" ] && echo true || echo false)"
check "preview removed after publish" "{}" "$( [ ! -e "$t/www/preview/$tok" ] && echo true || echo false)"
check "merge commit authored by the approver" "{}" "$(git -C "$G" log -1 --format='%an %s' main | grep -q '^aline Publish: Prix de Louise' && echo true || echo false)"
check "edits authored by the member" "{}" "$(git -C "$G" log --format=%an -3 main^2 | grep -qx dana && echo true || echo false)"
r=$(call admin site_read '{"path":"creations/bague-en-or/louise"}'); check "live site has the change" "$r" '.text | test("price: 690")'

r=$(call admin proposal_start '{"title":"Essai à jeter"}'); Q=$(text "$r" | sed -n 's/^proposal `\([^`]*\)`.*/\1/p')
r=$(call admin page_delete "$(jq -nc --arg p "$Q" '{proposal:$p,path:"creations/collier"}')"); check "section with pages is protected" "$r" '.isError'
r=$(call admin proposal_discard "$(jq -nc --arg p "$Q" '{proposal:$p}')"); check "discard" "$r" '.isError | not'
r=$(call admin site_overview '{}'); check "no open proposal left" "$r" '.text | test("Open proposals: none")'
check "no proposal branch left" "{}" "$( [ -z "$(git -C "$G" for-each-ref refs/heads/wagu/)" ] && echo true || echo false)"

# ---- design changes (theme files) through mcp-git, checked by mcp-site
r=$(gcall member file_list '{"dir":"sites/main/layouts"}'); check "file_list shows templates" "$r" '.text | test("sites/main/layouts/baseof.html")'
r=$(gcall member file_read '{"path":"sites/main/layouts/home.html"}'); check "file_read a template" "$r" '(.isError | not) and (.text | test("define"))'
r=$(gcall member file_read '{"path":"../../../etc/passwd"}'); check "file_read refuses .." "$r" '.isError'
r=$(call member proposal_start '{"title":"Refonte animations"}'); D=$(text "$r" | sed -n 's/^proposal `\([^`]*\)`.*/\1/p')
check "proposal_start points to the git tools" "$r" ".text | test(\"server Git\") and test(\"wagu/$D\")"
B_D="wagu/$D"
r=$(gcall member file_write "$(jq -nc --arg b "$B_D" '{branch:"main",path:"sites/main/assets/js/x.js",content:"x"}')"); check "main is protected" "$r" '.isError and (.text | test("protected"))'
r=$(gcall member file_write "$(jq -nc --arg b "$B_D" '{branch:$b,path:"customer.toml",content:"x"}')"); check "outside the site: refused by the check" "$r" '.isError and (.text | test("only the site"))'
for bad in "sites/main/config/_default/hugo.toml" "sites/main/.htaccess" "sites/main/themes/x/layouts/a.html" "sites/main/static/run.sh"; do
  r=$(gcall member file_write "$(jq -nc --arg b "$B_D" --arg p "$bad" '{branch:$b,path:$p,content:"x"}')"); check "refused: $bad" "$r" '.isError and (.text | test("refused"))'
done
# Issue #4: front-end sources in the site's src/ (never published), not elsewhere.
r=$(gcall member file_write "$(jq -nc --arg b "$B_D" '{branch:$b,path:"sites/main/src/Carousel.svelte",content:"<script>let i = 0</script>\n<button on:click={() => i++}>{i}</button>\n"}')")
check "src/*.svelte accepted (not published)" "$r" '.isError | not'
for bad in "sites/main/assets/js/Carousel.svelte" "sites/main/static/js/app.ts" "sites/main/layouts/x.vue" "sites/main/src/node_modules/a/index.js"; do
  r=$(gcall member file_write "$(jq -nc --arg b "$B_D" --arg p "$bad" '{branch:$b,path:$p,content:"x"}')"); check "refused: $bad" "$r" '.isError and (.text | test("refused"))'
done
r=$(call member proposal_preview "$(jq -nc --arg p "$D" '{proposal:$p}')"); ptok=$(text "$r" | grep -o 'https://preview.test/[0-9a-f]*/' | head -1 | cut -d/ -f4)
check "src/ is not in the build" "{}" "$( [ -n "$ptok" ] && [ -f "$t/www/preview/$ptok/index.html" ] && ! find "$t/www/preview/$ptok" -name '*.svelte' | grep -q . && [ ! -e "$t/www/preview/$ptok/src" ] && echo true || echo false)"
# Issue #3: page_check reads the team's own sites only (here unreachable: no edge).
r=$(call member page_check '{"path":"https://evil.example/"}'); check "page_check: another address refused" "$r" '.isError and (.text | test("own sites only"))'
r=$(call member page_check '{"site":"nope"}'); check "page_check: unknown site refused" "$r" '.isError and (.text | test("no site"))'
r=$(call member page_check '{"path":"/a-propos/"}'); check "page_check: the site's address, by its public name" "$r" '.isError and (.text | test("https://site.test/a-propos/ could not be reached"))'
CSS=$(show main:sites/main/assets/css/main.css)
css=$(grep -v '^\s*$' <<<"$CSS" | while IFS= read -r l; do [ "$(grep -cF -- "$l" <<<"$CSS")" = 1 ] && { printf '%s' "$l"; break; }; done)
r=$(gcall member file_replace "$(jq -nc --arg b "$B_D" --arg o "$css" '{branch:$b,path:"sites/main/assets/css/main.css",old:$o,new:($o + "\n/* refonte */"),message:"Refonte CSS"}')")
check "member edits CSS (file_replace, checked)" "$r" '(.isError | not) and (.text | test("checked"))'
r=$(gcall member file_replace "$(jq -nc --arg b "$B_D" '{branch:$b,path:"sites/main/assets/css/main.css",old:"no such text here",new:"x"}')")
check "file_replace: old not found" "$r" '.isError and (.text | test("not found"))'
r=$(gcall member file_write "$(jq -nc --arg b "$B_D" '{branch:$b,path:"sites/main/assets/js/anim.js",content:"document.documentElement.classList.add(\"js\");\n"}')")
check "file_write a script" "$r" '(.isError | not) and (.text | test("written"))'
h0=$(git -C "$G" rev-parse "$B_D")
r=$(gcall member file_write "$(jq -nc --arg b "$B_D" '{branch:$b,path:"sites/main/layouts/_partials/broken.html",content:"{{ if }}"}')")
check "broken template: refused, nothing saved" "$r" '.isError and (.text | test("nothing was saved")) and (.text | test("does not build")) and (.text | test("broken.html"))'; echo "     error shown to the model: $(text "$r" | tr '\n' ' ' | cut -c1-200)"
check "  branch unchanged" "{}" "$( [ "$(git -C "$G" rev-parse "$B_D")" = "$h0" ] && echo true || echo false)"
r=$(gcall member file_write "$(jq -nc --arg b "$B_D" '{branch:$b,path:"sites/main/layouts/404.html",content:"{{ os.Getenv \"HOME\" }}"}')")
check "getenv blocked by the Hugo lock" "$r" '.isError and (.text | test("not whitelisted|access denied"))'
r=$(gcall member file_write "$(jq -nc --arg b "$B_D" '{branch:$b,path:"sites/main/layouts/404.html",content:"{{ with try (resources.GetRemote \"https://example.com/\") }}{{ with .Err }}BLOCKED{{ else }}FETCHED{{ end }}{{ end }}"}')")
r=$(call member proposal_preview "$(jq -nc --arg p "$D" '{proposal:$p}')"); tk=$(text "$r" | grep -o 'preview.test/[0-9a-f]*' | head -1 | cut -d/ -f2)
check "remote resources denied by the Hugo lock" "{}" "$(grep -q BLOCKED "$t/www/preview/$tk/404.html" 2>/dev/null && echo true || echo false)"
gcall member file_delete "$(jq -nc --arg b "$B_D" '{branch:$b,path:"sites/main/layouts/404.html"}')" >/dev/null
toml=$(show main:sites/main/hugo.toml)
for bad in '[module]\n[[module.mounts]]\nsource = "/etc"\ntarget = "static"' 'staticDir = ["/etc"]' '[security.funcs]\ngetenv = [".*"]' 'theme = "x"'; do
  r=$(gcall member file_write "$(jq -nc --arg b "$B_D" --arg c "$toml"$'\n'"$(printf "$bad")" '{branch:$b,path:"sites/main/hugo.toml",content:$c}')")
  check "hugo.toml refuses: ${bad%%\\n*}" "$r" '.isError and (.text | test("cannot be changed"))'
done
accent=$(grep -m1 -o '^accent = "[^"]*"' <<<"$toml")
r=$(gcall member file_replace "$(jq -nc --arg b "$B_D" --arg o "$accent" '{branch:$b,path:"sites/main/hugo.toml",old:$o,new:"accent = \"#b8925a\""}')")
check "hugo.toml params can change" "$r" '(.isError | not)'
r=$(call member proposal_preview "$(jq -nc --arg p "$D" '{proposal:$p}')"); check "design preview builds" "$r" '.isError | not'
gcall member file_write "$(jq -nc --arg b "$B_D" '{branch:$b,path:"sites/main/assets/js/anim.js",content:"// v2\n"}')" >/dev/null
r=$(call admin proposal_list '{}')
check "proposal_list: design kind, author, outdated preview" "$r" '(.text | test("DESIGN")) and (.text | test("prepared by dana")) and (.text | test("OUTDATED"))'
r=$(call admin proposal_start '{"title":"Brouillon admin"}'); E=$(text "$r" | sed -n 's/^proposal `\([^`]*\)`.*/\1/p')
r=$(call member proposal_discard "$(jq -nc --arg p "$E" '{proposal:$p}')"); check "member cannot discard an admin's proposal" "$r" '.isError and (.text | test("only its author"))'
r=$(call admin proposal_discard "$(jq -nc --arg p "$E" '{proposal:$p}')"); check "admin discards" "$r" '.isError | not'
r=$(call member proposal_publish "$(jq -nc --arg p "$D" '{proposal:$p}')"); check "member cannot publish a design" "$r" '.isError'
r=$(call admin proposal_publish "$(jq -nc --arg p "$D" '{proposal:$p}')"); check "admin publishes the design" "$r" '.isError | not'
check "live has the CSS change" "{}" "$(grep -rq 'b8925a' "$t/www/live/current" && echo true || echo false)"
check "design branch merged into main" "{}" "$(git -C "$G" log -1 --format=%s main | grep -q '^Publish: Refonte animations' && echo true || echo false)"
check "proposal branch gone" "{}" "$( ! git -C "$G" rev-parse --verify -q "refs/heads/wagu/$D" >/dev/null && echo true || echo false)"

r=$(call admin site_history '{}'); check "history lists publications" "$r" '.text | test("Publish: Prix de Louise")'
c=$(text "$r" | grep 'Publish: Prix de Louise' | head -1 | cut -d' ' -f1)
r=$(call member publication_revert "$(jq -nc --arg c "$c" '{commit:$c}')"); check "member prepares a revert" "$r" '(.isError | not) and (.text | test("undoes"))'
R=$(text "$r" | sed -n 's/^proposal `\([^`]*\)`.*/\1/p')
r=$(call member publication_revert '{"commit":"zzzz;rm"}'); check "revert validates the commit" "$r" '.isError'
r=$(call admin proposal_publish "$(jq -nc --arg p "$R" '{proposal:$p}')"); check "admin publishes the revert" "$r" '.isError | not'
r=$(call admin site_read '{"path":"creations/bague-en-or/louise"}'); check "price back to 640" "$r" '.text | test("price: 640")'
check "revert keeps the design" "{}" "$(show main:sites/main/assets/css/main.css | grep -q 'refonte' && echo true || echo false)"

# ---- batch: src_get, src_apply (all or nothing, checked)
r=$(gcall member src_get '{"dir":"sites/main/layouts"}'); check "src_get: a folder at once" "$r" '(.text | test("===== sites/main/layouts/baseof.html")) and (.text | test("===== sites/main/layouts/home.html"))'
r=$(gcall member src_get '{"paths":["sites/main/layouts/home.html","sites/main/hugo.toml"]}'); check "src_get: chosen paths only" "$r" '(.text | test("===== sites/main/layouts/home.html")) and (.text | test("===== sites/main/hugo.toml")) and (.text | test("baseof") | not)'
r=$(gcall member src_get '{"paths":["../../.git/config"]}'); check "src_get refuses .." "$r" '.isError'
r=$(call member proposal_start '{"title":"Refonte en lot"}'); B=$(text "$r" | sed -n 's/^proposal `\([^`]*\)`.*/\1/p'); BB="wagu/$B"
head0=$(git -C "$G" rev-parse "$BB")
HOME_T=$(show "$BB:sites/main/layouts/home.html")
home=$(grep -v '^\s*$' <<<"$HOME_T" | while IFS= read -r l; do [ "$(grep -cF -- "$l" <<<"$HOME_T")" = 1 ] && case "$l" in *define*) ;; *) printf '%s' "$l"; break;; esac; done)
CSS=$(show "$BB:sites/main/assets/css/main.css")
cssl=$(grep -v '^\s*$' <<<"$CSS" | while IFS= read -r l; do [ "$(grep -cF -- "$l" <<<"$CSS")" = 1 ] && { printf '%s' "$l"; break; }; done)
r=$(gcall member src_apply "$(jq -nc --arg b "$BB" --arg o "$home" --arg c "$cssl" '{branch:$b,message:"Bandeau promo",changes:[
  {path:"sites/main/layouts/home.html",old:$o,new:("{{ partial \"promo.html\" . }}\n" + $o)},
  {path:"sites/main/layouts/_partials/promo.html",content:"<aside class=\"promo\">Nouveautés</aside>\n"},
  {path:"sites/main/assets/css/main.css",op:"replace",old:$c,new:($c + "\n.promo{padding:1rem}")},
  {path:"sites/main/assets/css/main.css",op:"replace",old:".promo{padding:1rem}",new:".promo{padding:2rem;text-align:center}"}]}')")
check "src_apply: partial + its caller + 2 replaces, one commit" "$r" '(.isError | not) and (.text | test("\\(3 file"))'
check "  exactly one commit for the batch" "{}" "$( [ "$(git -C "$G" rev-list --count "$head0..$BB")" = 1 ] && echo true || echo false)"
check "  sequential replaces in one file" "{}" "$(show "$BB:sites/main/assets/css/main.css" | grep -q 'padding:2rem;text-align:center' && echo true || echo false)"
head1=$(git -C "$G" rev-parse "$BB")
r=$(gcall member src_apply "$(jq -nc --arg b "$BB" '{branch:$b,changes:[{path:"sites/main/assets/js/extra.js",content:"// ok\n"},{path:"sites/main/assets/css/main.css",old:"no such passage",new:"x"}]}')")
check "src_apply: one bad change -> nothing applied" "$r" '.isError and (.text | test("nothing was applied")) and (.text | test("#2"))'
r=$(gcall member src_apply "$(jq -nc --arg b "$BB" '{branch:$b,changes:[{path:"sites/main/assets/js/extra.js",content:"// ok\n"},{path:"sites/main/layouts/_partials/bad.html",content:"{{ if }}"}]}')")
check "src_apply: batch that breaks the build -> refused" "$r" '.isError and (.text | test("does not build")) and (.text | test("bad.html"))'
check "  branch as before" "{}" "$( [ "$(git -C "$G" rev-parse "$BB")" = "$head1" ] && echo true || echo false)"
r=$(gcall member src_apply "$(jq -nc --arg b "$BB" '{branch:$b,changes:[{path:"sites/main/hugo.toml",op:"replace",old:"[params]",new:"staticDir = [\"/etc\"]\n[params]"}]}')"); check "src_apply: hugo.toml checked" "$r" '.isError and (.text | test("cannot be changed"))'
r=$(gcall member src_apply "$(jq -nc --arg b "$BB" '{branch:$b,changes:[{path:"sites/main/layouts/_partials/promo.html",op:"delete"},{path:"sites/main/layouts/home.html",old:"{{ partial \"promo.html\" . }}\n",new:""}]}')")
check "src_apply: delete a partial and its use together" "$r" '(.isError | not) and (.text | test("deleted: sites/main/layouts/_partials/promo.html"))'
r=$(call member proposal_preview "$(jq -nc --arg p "$B" '{proposal:$p}')"); check "batch proposal previews" "$r" '.isError | not'
call member proposal_discard "$(jq -nc --arg p "$B" '{proposal:$p}')" >/dev/null

# ---- photos (GitHub #29, #2): a chat attachment into a proposal, image_read
att() { echo "/workspace/attachments/$TH/$1"; }
r=$(call member proposal_start '{"title":"Photos atelier"}'); PH=$(text "$r" | sed -n 's/^proposal `\([^`]*\)`.*/\1/p')
r=$(call member photo_upload "$(jq -nc --arg p "$PH" --arg a "$(att 1a2b3c4d-Bague_Louise.jpg)" '{proposal:$p,attachment:$a}')")
check "photo_upload: the attachment under static/images/, the path for the pages" "$r" '(.isError | not) and (.text | test("static/images/bague-louise.jpg")) and (.text | test("use the path /images/bague-louise.jpg"))'
check "  the same bytes in the proposal's branch" "{}" "$(git -C "$G" show "wagu/$PH:sites/main/static/images/bague-louise.jpg" | cmp -s - "$AT/1a2b3c4d-Bague_Louise.jpg" && echo true || echo false)"
check "  authored by the member, main untouched" "{}" "$(git -C "$G" log -1 --format=%an "wagu/$PH" | grep -qx dana && ! git -C "$G" cat-file -e main:sites/main/static/images/bague-louise.jpg 2>/dev/null && echo true || echo false)"
r=$(call member photo_upload "$(jq -nc --arg p "$PH" --arg a "$(att 1a2b3c4d-Bague_Louise.jpg)" '{proposal:$p,attachment:$a}')")
check "photo_upload: a name taken -> -2" "$r" '.text | test("static/images/bague-louise-2.jpg")'
r=$(call member photo_upload "$(jq -nc --arg p "$PH" --arg a "$(att 5e6f7a8b-capture.png)" '{proposal:$p,attachment:$a,name:"Atelier été.jpg"}')")
check "photo_upload: a chosen name, the extension from the content" "$r" '.text | test("static/images/atelier-ete.png")'
h0=$(git -C "$G" rev-parse "wagu/$PH")
r=$(call member photo_upload "$(jq -nc --arg p "$PH" --arg a "$(att 0a0b0c0d-faux.jpg)" '{proposal:$p,attachment:$a}')")
check "photo_upload: not an image by its content (svg named .jpg) refused" "$r" '.isError and (.text | test("not an image"))'
r=$(call member photo_upload "$(jq -nc --arg p "$PH" --arg a "$(att 0e0f1011-iphone.heic)" '{proposal:$p,attachment:$a}')")
check "photo_upload: HEIC refused with advice" "$r" '.isError and (.text | test("JPEG"))'
r=$(call member photo_upload "$(jq -nc --arg p "$PH" --arg a "$(att 12131415-lourde.jpg)" '{proposal:$p,attachment:$a}')")
check "photo_upload: over 5 MB refused" "$r" '.isError and (.text | test("too large"))'
r=$(call member photo_upload "$(jq -nc --arg p "$PH" '{proposal:$p,attachment:"/etc/passwd"}')")
check "photo_upload: not an attachment path refused" "$r" '.isError and (.text | test("not a chat attachment"))'
r=$(call member photo_upload "$(jq -nc --arg p "$PH" --arg a "/workspace/attachments/$TH/../../../../etc/passwd" '{proposal:$p,attachment:$a}')")
check "photo_upload: .. refused" "$r" '.isError and (.text | test("invalid"))'
r=$(call member photo_upload "$(jq -nc --arg a "$(att 1a2b3c4d-Bague_Louise.jpg)" '{proposal:"nope",attachment:$a}')")
check "photo_upload: unknown proposal refused" "$r" '.isError and (.text | test("unknown proposal"))'
check "  nothing saved by the refusals" "{}" "$( [ "$(git -C "$G" rev-parse "wagu/$PH")" = "$h0" ] && echo true || echo false)"
r=$(call member piece_upsert "$(jq -nc --arg p "$PH" '{proposal:$p,collection:"bague-en-or",slug:"louise",set:{image:"/images/bague-louise.jpg"}}')")
r=$(call member proposal_preview "$(jq -nc --arg p "$PH" '{proposal:$p}')"); tk=$(text "$r" | grep -o 'preview.test/[0-9a-f]*' | head -1 | cut -d/ -f2)
check "preview: the photo served and used by the piece" "$r" '(.isError | not) and (.text | test("static/images/bague-louise.jpg"))'
check "  in the preview build" "{}" "$(cmp -s "$t/www/preview/$tk/images/bague-louise.jpg" "$AT/1a2b3c4d-Bague_Louise.jpg" && grep -q 'src=/images/bague-louise.jpg' "$t/www/preview/$tk/creations/bague-en-or/louise/index.html" && echo true || echo false)"
r=$(call member image_read "$(jq -nc --arg p "$PH" '{path:"static/images/bague-louise.jpg",proposal:$p}')")
check "image_read: a site photo by its static/ path (in a proposal)" "$r" "(.isError | not) and (.text == \"VU image/jpeg $(stat -c %s "$AT/1a2b3c4d-Bague_Louise.jpg")\")"
r=$(call member image_read "$(jq -nc --arg p "$PH" '{path:"/images/atelier-ete.png",proposal:$p}')"); check "image_read: by its /images/ path" "$r" '.text | test("^VU image/png")'
r=$(call member image_read '{"path":"static/images/bague-louise.jpg"}'); check "image_read: not on the live site yet, the alternatives said" "$r" '.isError and (.text | test("no file")) and (.text | test("https://"))'
r=$(call member image_read "$(jq -nc --arg u "http://127.0.0.1:$fport/img.png" '{path:$u}')"); check "image_read: a web address" "$r" '(.isError | not) and (.text == "VU image/png 72")'
r=$(call member image_read "$(jq -nc --arg u "http://127.0.0.1:$fport/moved" '{path:$u}')"); check "image_read: a redirect followed" "$r" '.text == "VU image/png 72"'
r=$(call member image_read "$(jq -nc --arg u "http://127.0.0.1:$fport/page.html" '{path:$u}')"); check "image_read: a web page refused, the alternatives said" "$r" '.isError and (.text | test("not an image")) and (.text | test("attachments"))'
r=$(call member image_read "$(jq -nc --arg u "http://127.0.0.1:$fport/big.jpg" '{path:$u}')"); check "image_read: a web image over 10 MB refused" "$r" '.isError and (.text | test("too large"))'
r=$(call member image_read "$(jq -nc --arg u "http://127.0.0.1:$fport/none.jpg" '{path:$u}')"); check "image_read: HTTP 404 said" "$r" '.isError and (.text | test("HTTP 404"))'
r=$(call member image_read '{"path":"ftp://example.com/x.jpg"}'); check "image_read: other schemes refused" "$r" '.isError and (.text | test("nothing else"))'
call member proposal_discard "$(jq -nc --arg p "$PH" '{proposal:$p}')" >/dev/null

# ---- image_read through the team's own images provider (VISION_PROVIDER,
# docs/developers/llm-providers.md): never the LLM_* endpoint, the key
# masked in an error.
vread() { # $1 VISION_PROVIDER, $2 VISION_API_KEY -> image_read of an attachment
  local vp=$((port + 5)) vpid r
  LISTEN=127.0.0.1:$vp MCP_USERS_FILE=$t/etc/users.json WORK_DIR=$t/work WWW_DIR=$t/www GIT_URL=http://127.0.0.1:$gport INTERNAL_KEY=$KEY \
    HUGO_LOCK=$here/mcp/site/hugo-lock.toml SITE_URL=https://site.test/ PREVIEW_URL=https://preview.test/ RUST_LOG=warn \
    ATTACH_ROOT=$t/attach LLM_API_KEY=test-key LLM_BASE_URL=http://127.0.0.1:$fport/v1 VISION_MODEL=fake VISION_PROVIDER="$1" VISION_API_KEY="$2" \
    "$bin" >"$t/vision.log" 2>&1 &
  vpid=$!
  for _ in $(seq 50); do curl -sf "http://127.0.0.1:$vp/health" >/dev/null && break; sleep 0.1; done
  local s; s=$(session "http://127.0.0.1:$vp/mcp" "$M")
  r=$(rpc "http://127.0.0.1:$vp/mcp" "$M" "$s" image_read "$(jq -nc --arg a "$(att 5e6f7a8b-capture.png)" '{path:$a}')")
  kill $vpid 2>/dev/null; wait $vpid 2>/dev/null
  echo "$r"
}
PNGLEN=$(stat -c %s "$AT/5e6f7a8b-capture.png")
r=$(vread "{\"id\":\"mistral\",\"kind\":\"openai-compatible\",\"url\":\"http://127.0.0.1:$fport/oai/v1\",\"model\":\"pixtral-x\"}" team-oai-key)
check "image_read: the team's OpenAI-compatible images provider (its model, its key, a data URL)" "$r" "(.isError | not) and (.text == \"VUO pixtral-x image/png $PNGLEN\")"
r=$(vread "{\"id\":\"claude\",\"kind\":\"anthropic\",\"url\":\"http://127.0.0.1:$fport/anth/v1\",\"model\":\"claude-eye\"}" team-anth-key)
check "image_read: the team's Anthropic images provider (Messages, a base64 image block)" "$r" "(.isError | not) and (.text == \"VUA claude-eye image/png $PNGLEN\")"
r=$(vread "{\"id\":\"claude\",\"kind\":\"anthropic\",\"url\":\"http://127.0.0.1:$fport/anth\",\"model\":\"claude-eye\"}" team-wrong-key)
check "image_read: a refused key said, the key masked (answer and log)" "$r" '.isError and (.text | test("refused \\(401\\)")) and (.text | test("team-wrong-key") | not)'
check "  not in mcp-site's log either" "{}" "$(grep -q team-wrong-key "$t/vision.log" && echo false || echo true)"

# ---- several sites
r=$(call admin site_overview '{}'); check "overview lists the sites" "$r" '(.text | test("boutique: https://boutique-site.test/")) and (.text | test("main: https://site.test/"))'
r=$(call admin site_overview '{"site":"boutique"}'); check "overview of another site" "$r" '(.text | test("Live site `boutique`")) and (.text | test("contact.md"))'
r=$(call admin proposal_start '{"title":"x","site":"nope"}'); check "proposal on an unknown site refused" "$r" '.isError and (.text | test("no site"))'
r=$(call member proposal_start '{"title":"Contact boutique","site":"boutique"}'); S2=$(text "$r" | sed -n 's/^proposal `\([^`]*\)`.*/\1/p')
check "proposal for the site boutique" "$r" '(.text | test("for the site `boutique`")) and (.text | test("sites/boutique/"))'
r=$(call member page_edit "$(jq -nc --arg p "$S2" '{proposal:$p,path:"contact.md",set:{description:"Écrivez à la boutique (MULTI)"}}')")
check "page_edit on the boutique's page" "$r" '(.isError | not) and (.text | test("MULTI"))'
r=$(call member site_read "$(jq -nc --arg p "$S2" '{proposal:$p,path:"contact.md",site:"main"}')"); check "a proposal's site cannot be overridden" "$r" '.isError and (.text | test("is for the site"))'
r=$(gcall member file_write "$(jq -nc --arg b "wagu/$S2" '{branch:$b,path:"sites/main/assets/css/x.css",content:"a{}"}')")
check "check: a proposal changes its own site only" "$r" '.isError and (.text | test("for the site `boutique`, not `main`"))'
r=$(gcall member file_write "$(jq -nc --arg b "wagu/$S2" '{branch:$b,path:"sites/neuf/hugo.toml",content:"title = \"x\""}')")
check "check: no new site from a proposal" "$r" '.isError and (.text | test("no site `neuf`"))'
r=$(gcall member file_write "$(jq -nc --arg b "wagu/$S2" '{branch:$b,path:"sites/boutique/layouts/_partials/x.html",content:"{{ if }}"}')")
check "check: the boutique is built (broken template refused)" "$r" '.isError and (.text | test("site `boutique` does not build"))'
r=$(call member proposal_preview "$(jq -nc --arg p "$S2" '{proposal:$p}')"); check "boutique preview builds" "$r" '(.isError | not) and (.text | test("changed: content/contact.md"))'
r=$(call admin proposal_list '{}'); check "proposal_list names the site" "$r" '.text | test("Contact boutique\" \\(site boutique\\)")'
r=$(call admin proposal_publish "$(jq -nc --arg p "$S2" '{proposal:$p}')"); check "admin publishes on the boutique" "$r" '(.isError | not) and (.text | test("https://boutique-site.test/"))'
check "live-boutique has it" "{}" "$(grep -q MULTI "$t/www/live-boutique/current/contact/index.html" && echo true || echo false)"
check "the main site untouched" "{}" "$( ! grep -rq MULTI "$t/www/live/current" && echo true || echo false)"
r=$(call admin site_history '{"site":"boutique"}'); check "history of the boutique" "$r" '.text | test("Publish: Contact boutique")'
r=$(call admin site_history '{}'); check "history of main leaves it out" "$r" '.text | test("Contact boutique") | not'
c=$(text "$(call admin site_history '{"site":"boutique"}')" | grep 'Publish: Contact boutique' | head -1 | cut -d' ' -f1)
r=$(call member publication_revert "$(jq -nc --arg c "$c" '{commit:$c}')"); RB=$(text "$r" | sed -n 's/^proposal `\([^`]*\)`.*/\1/p')
r=$(call admin proposal_list '{}'); check "a revert's proposal is for that site" "$r" ".text | test(\"$RB\") and test(\"site boutique\")"
# Removed on main (as `wgd site <id> remove`): the check lets main do it,
# build-live drops its releases and its open proposal.
ik() { curl -s -X POST -H "x-wgd-internal-key: $KEY" -H 'Content-Type: application/json' -d "$2" "http://127.0.0.1:$gport/internal/$1"; }
del=$(git -C "$G" ls-tree -r --name-only main -- sites/boutique | jq -Rnc '[inputs | {path: ., content: null}]')
r=$(ik commit "$(jq -nc --argjson c "$del" '{repo:"workspace",branch:"wagu/x-none",who:{login:"aline"},message:"no",changes:$c}')"); check "a site is not removed from a branch" "{\"r\":$(jq -Rs . <<<"$r")}" '.r | test("cannot be removed|no branch")'
r=$(ik commit "$(jq -nc --argjson c "$del" --arg e "$(git -C "$G" rev-parse main)" '{repo:"workspace",branch:"main",expect:$e,who:{login:"aline",email:"aline@example.test",role:"admin"},message:"site boutique removed",changes:$c}')")
check "removed on main: accepted" "{\"r\":$(jq -Rs . <<<"$r")}" '.r | test("commit")'
out=$(MCP_USERS_FILE=$t/etc/users.json WORK_DIR=$t/work WWW_DIR=$t/www GIT_URL=http://127.0.0.1:$gport INTERNAL_KEY=$KEY HUGO_LOCK=$here/mcp/site/hugo-lock.toml SITE_URL=https://site.test/ PREVIEW_URL=https://preview.test/ RUST_LOG=warn "$bin" build-live 2>&1)
echo "     build-live: $out"
check "build-live: main built, boutique gone, its proposal dropped" "{}" "$(grep -q 'boutique: removed' <<<"$out" && grep -q "proposal $RB" <<<"$out" && [ ! -e "$t/www/live-boutique" ] && [ -L "$t/www/live/current" ] && echo true || echo false)"
r=$(call admin site_overview '{}'); check "overview: one site again" "$r" '(.text | test("boutique") | not) and (.text | test("Open proposals: none"))'
del=$(git -C "$G" ls-tree -r --name-only main -- sites/main | jq -Rnc '[inputs | {path: ., content: null}]')
r=$(ik commit "$(jq -nc --argjson c "$del" --arg e "$(git -C "$G" rev-parse main)" '{repo:"workspace",branch:"main",expect:$e,who:{login:"aline"},message:"no",changes:$c}')")
check "main is never removed" "{\"r\":$(jq -Rs . <<<"$r")}" '.r | test("cannot be removed")'

# ---- page_screenshot (issue #3): the server's renderer (wgd-shot) with a
# real Chromium (CHROMIUM=…), the live site faked over HTTPS (self-signed).
r=$(curl -s -H "Authorization: Bearer $M" -H "Mcp-Session-Id: $SM" -H 'Content-Type: application/json' -H 'Accept: application/json, text/event-stream' \
  -d '{"jsonrpc":"2.0","id":99,"method":"tools/list"}' "$U" | sed -n 's/^data: //p' | jq -c '{names: [.result.tools[].name]}')
check "page_screenshot: not offered without the module (no SHOT_URL)" "$r" '(.names | index("page_check")) and (.names | index("page_screenshot") | not)'
if [ -n "${CHROMIUM:-}" ]; then
  sbin=${SHOT_BIN:-$(dirname "$bin")/wgd-shot}
  openssl req -x509 -newkey rsa:2048 -nodes -keyout "$t/k.pem" -out "$t/c.pem" -days 1 -subj /CN=site.test -addext subjectAltName=DNS:site.test 2>/dev/null
  cat >"$t/live.mjs" <<'JS'
import https from 'node:https'
import fs from 'node:fs'
const d = process.argv[2]
const s = https.createServer({ key: fs.readFileSync(`${d}/k.pem`), cert: fs.readFileSync(`${d}/c.pem`) }, (req, res) => {
  res.writeHead(200, { 'Content-Type': 'text/html' })
  res.end('<!doctype html><body style="background:#eee"><h1 id=t>Atelier</h1><script>document.getElementById("t").textContent = "Atelier (JS)"</script>')
})
s.listen(0, '127.0.0.1', () => console.log(s.address().port))
JS
  node "$t/live.mjs" "$t" >"$t/live.port" &
  lpid=$!
  for _ in $(seq 50); do [ -s "$t/live.port" ] && break; sleep 0.1; done
  SK="shot-key-$RANDOM$RANDOM$RANDOM"
  printf '{"teams":{"test":{"key_sha256":"%s","hosts":["site.test"]}}}' "$(h "$SK")" >"$t/shot.json"
  sport=$((port + 2)); mport=$((port + 3))
  LISTEN=127.0.0.1:$sport SHOT_CONFIG=$t/shot.json SHOT_CONNECT=127.0.0.1:$(cat "$t/live.port") SHOT_INSECURE_TLS=1 RUST_LOG=warn "$sbin" &
  spid=$!
  LISTEN=127.0.0.1:$mport MCP_USERS_FILE=$t/etc/users.json WORK_DIR=$t/work WWW_DIR=$t/www GIT_URL=http://127.0.0.1:$gport INTERNAL_KEY=$KEY \
    HUGO_LOCK=$here/mcp/site/hugo-lock.toml SITE_URL=https://site.test/ PREVIEW_URL=https://preview.test/ RUST_LOG=warn \
    ATTACH_ROOT=$t/attach LLM_API_KEY=test-key LLM_BASE_URL=http://127.0.0.1:$fport/v1 VISION_MODEL=fake \
    SHOT_URL=http://127.0.0.1:$sport SHOT_KEY=$SK "$bin" &
  mpid=$!
  trap 'kill $pid $gpid $fpid $lpid $spid $mpid 2>/dev/null || true; rm -rf "$t"' EXIT
  for _ in $(seq 50); do curl -sf "http://127.0.0.1:$mport/health" >/dev/null && curl -sf "http://127.0.0.1:$sport/health" >/dev/null && break; sleep 0.1; done
  U2="http://127.0.0.1:$mport/mcp"; S2M=$(session "$U2" "$M")
  scall() { rpc "$U2" "$M" "$S2M" "$1" "$2"; }
  r=$(curl -s -H "Authorization: Bearer $M" -H "Mcp-Session-Id: $S2M" -H 'Content-Type: application/json' -H 'Accept: application/json, text/event-stream' \
    -d '{"jsonrpc":"2.0","id":99,"method":"tools/list"}' "$U2" | sed -n 's/^data: //p' | jq -c '{names: [.result.tools[].name]}')
  check "page_screenshot: offered with the module" "$r" '.names | index("page_screenshot")'
  r=$(scall page_screenshot '{"path":"/a-propos/","width":800,"height":600}')
  check "page_screenshot: a page of the live site, at the size asked" "$r" '(.isError | not) and (.text | test("^Screenshot of https://site.test/a-propos/ at 800 x 600: /screenshots/[0-9a-f]+\\.png"))'
  SP=$(text "$r" | grep -o '/screenshots/[0-9a-f]*\.png' | head -1)
  SF="$t/work/shots/${SP#/screenshots/}"
  check "page_screenshot: kept in the work directory" "{}" "$( [ -f "$SF" ] && echo true || echo false)"
  r=$(scall image_read "$(jq -nc --arg p "$SP" '{path:$p}')")
  check "image_read reads the screenshot" "$r" "(.isError | not) and (.text == \"VU image/png $(stat -c %s "$SF" 2>/dev/null)\")"
  r=$(scall page_screenshot '{"width":390,"height":844,"question":"Le titre est-il lisible ?"}')
  check "page_screenshot: a phone size, the question answered right away" "$r" '(.text | test("at 390 x 844")) and (.text | test("What it shows: VU image/png"))'
  r=$(scall page_screenshot '{"path":"https://evil.example/"}'); check "page_screenshot: another address refused" "$r" '.isError and (.text | test("own sites only"))'
  r=$(scall page_screenshot '{"site":"nope"}'); check "page_screenshot: unknown site refused" "$r" '.isError and (.text | test("no site"))'
  r=$(scall page_screenshot '{"width":5000}'); check "page_screenshot: size out of bounds" "$r" '.isError and (.text | test("width 320 to 1920"))'
  r=$(scall image_read '{"path":"/screenshots/../shots.png"}'); check "image_read: a bad screenshot path refused" "$r" '.isError and (.text | test("invalid screenshot path"))'
  printf '{"teams":{"test":{"key_sha256":"%s","hosts":["site.test"]}}}' "$(h other-key)" >"$t/shot.json"
  r=$(scall page_screenshot '{}'); check "page_screenshot: the renderer refuses a key it does not know" "$r" '.isError and (.text | test("refused \\(401\\)"))'
else
  echo "skip page_screenshot with a renderer (no CHROMIUM)"
fi

echo; [ $fails = 0 ] && echo "all checks passed" || { echo "$fails check(s) failed"; exit 1; }
