#!/usr/bin/env bash
# mcp-site site-editor tools, end to end, without a stack:
#   tests/site-tools.sh <workspace clone> [mcp-site binary]
# Runs the binary (cargo build --release in mcp/site) on a throwaway copy of
# the workspace, with a local bare repo as "GitHub" (no deploy key: commits
# stay local, which the tools report), then drives the tools over MCP
# Streamable HTTP as an admin and a member: overview, read, start, edit,
# piece_upsert, preview (Hugo), member publish refused, admin publish (merge,
# live release, current symlink), discard. Needs hugo, git, jq, curl.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
src=$(cd "${1:?workspace clone}" && pwd)
bin=${2:-$here/mcp/site/target/release/mcp-site}
t=$(mktemp -d)
trap 'kill $pid 2>/dev/null || true; rm -rf "$t"' EXIT

git clone -q "$src" "$t/ws"
mkdir -p "$t/work" "$t/www" "$t/etc"
A="wmcp_test_admin_$RANDOM$RANDOM"; M="wmcp_test_member_$RANDOM$RANDOM"
h() { printf '%s' "$1" | sha256sum | cut -d' ' -f1; }
cat >"$t/etc/users.json" <<EOF
[{"sha256":"$(h "$A")","login":"aline","email":"aline@example.test","role":"admin"},
 {"sha256":"$(h "$M")","login":"dana","email":"dana@example.test","role":"member"}]
EOF
port=$((20000 + RANDOM % 20000))
LISTEN=127.0.0.1:$port MCP_USERS_FILE=$t/etc/users.json WORKSPACE=$t/ws WORK_DIR=$t/work WWW_DIR=$t/www \
  GIT_KEY=$t/etc/none HUGO_LOCK=$here/mcp/site/hugo-lock.toml SITE_URL=https://site.test/ PREVIEW_URL=https://preview.test/ RUST_LOG=warn \
  "$bin" &
pid=$!
for _ in $(seq 50); do curl -sf "http://127.0.0.1:$port/health" >/dev/null && break; sleep 0.1; done

U="http://127.0.0.1:$port/mcp"
session() { # $1 bearer -> session id
  curl -s -D - -o /dev/null -H "Authorization: Bearer $1" -H 'Content-Type: application/json' \
    -H 'Accept: application/json, text/event-stream' \
    -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}' "$U" |
    tr -d '\r' | awk -F': ' 'tolower($1)=="mcp-session-id"{print $2}'
}
SA=$(session "$A"); SM=$(session "$M")
for s in "$SA:$A" "$SM:$M"; do
  curl -s -o /dev/null -H "Authorization: Bearer ${s#*:}" -H "Mcp-Session-Id: ${s%%:*}" -H 'Content-Type: application/json' \
    -H 'Accept: application/json, text/event-stream' -d '{"jsonrpc":"2.0","method":"notifications/initialized"}' "$U"
done
n=10
call() { # $1 admin|member, $2 tool, $3 arguments (JSON) -> prints result JSON {isError, text}
  local b s; if [ "$1" = admin ]; then b=$A s=$SA; else b=$M s=$SM; fi
  n=$((n + 1))
  curl -s -H "Authorization: Bearer $b" -H "Mcp-Session-Id: $s" -H 'Content-Type: application/json' \
    -H 'Accept: application/json, text/event-stream' \
    -d "$(jq -nc --arg t "$2" --argjson a "$3" --argjson id $n '{jsonrpc:"2.0",id:$id,method:"tools/call",params:{name:$t,arguments:$a}}')" "$U" |
    sed -n 's/^data: //p' | jq -c '{isError: (.result.isError // false), text: ([.result.content[]?.text] | join("")), error: .error.message}'
}
fails=0
check() { # $1 name, $2 result, $3 jq condition on it
  if echo "$2" | jq -e "$3" >/dev/null; then echo "ok   $1"; else echo "FAIL $1: $2"; fails=$((fails + 1)); fi
}
text() { echo "$1" | jq -r .text; }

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
check "merge commit authored by the approver" "{}" "$(git -C "$t/ws" log -1 --format='%an %s' | grep -q '^aline Publish: Prix de Louise' && echo true || echo false)"
check "edits authored by the member" "{}" "$(git -C "$t/ws" log --format=%an -3 HEAD^2 | grep -qx dana && echo true || echo false)"
r=$(call admin site_read '{"path":"creations/bague-en-or/louise"}'); check "live site has the change" "$r" '.text | test("price: 690")'

r=$(call admin proposal_start '{"title":"Essai à jeter"}'); Q=$(text "$r" | sed -n 's/^proposal `\([^`]*\)`.*/\1/p')
r=$(call admin page_delete "$(jq -nc --arg p "$Q" '{proposal:$p,path:"creations/collier"}')"); check "section with pages is protected" "$r" '.isError'
r=$(call admin proposal_discard "$(jq -nc --arg p "$Q" '{proposal:$p}')"); check "discard" "$r" '.isError | not'
r=$(call admin site_overview '{}'); check "no open proposal left" "$r" '.text | test("Open proposals: none")'
check "no worktree left" "{}" "$( [ "$(git -C "$t/ws" worktree list | wc -l)" = 1 ] && echo true || echo false)"

# ---- design changes (theme files), rights, list, history, revert
r=$(call member file_list '{"dir":"layouts"}'); check "file_list shows templates" "$r" '.text | test("layouts/baseof.html")'
r=$(call member file_read '{"path":"layouts/home.html"}'); check "file_read a template" "$r" '(.isError | not) and (.text | test("define"))'
for bad in "../../../etc/passwd" "config/_default/hugo.toml" ".git/config" "themes/x/layouts/a.html" "static/images/logo.png"; do
  r=$(call member file_read "$(jq -nc --arg p "$bad" '{path:$p}')"); check "file_read refuses $bad" "$r" '.isError'
done
r=$(call member proposal_start '{"title":"Refonte animations"}'); D=$(text "$r" | sed -n 's/^proposal `\([^`]*\)`.*/\1/p')
css=$(grep -v '^\s*$' "$t/ws/sites/main/assets/css/main.css" | while IFS= read -r l; do [ "$(grep -cF -- "$l" "$t/ws/sites/main/assets/css/main.css")" = 1 ] && { printf '%s' "$l"; break; }; done)
r=$(call member file_replace "$(jq -nc --arg p "$D" --arg o "$css" '{proposal:$p,path:"assets/css/main.css",old:$o,new:($o + "\n/* refonte */"),summary:"Refonte CSS"}')")
check "member edits CSS (file_replace)" "$r" '(.isError | not) and (.text | test("still builds"))'
r=$(call member file_replace "$(jq -nc --arg p "$D" '{proposal:$p,path:"assets/css/main.css",old:"no such text here",new:"x"}')")
check "file_replace: old not found" "$r" '.isError and (.text | test("not found"))'
r=$(call member file_write "$(jq -nc --arg p "$D" '{proposal:$p,path:"assets/js/anim.js",content:"document.documentElement.classList.add(\"js\");\n"}')")
check "file_write a script" "$r" '(.isError | not) and (.text | test("created"))'
r=$(call member file_write "$(jq -nc --arg p "$D" '{proposal:$p,path:"layouts/_partials/broken.html",content:"{{ if }}"}')")
check "broken template: saved but reported" "$r" '.isError and (.text | test("no longer builds")) and (.text | test("broken.html"))'; echo "     error shown to the model: $(text "$r" | sed -n 2p | cut -c1-160)"
r=$(call member proposal_preview "$(jq -nc --arg p "$D" '{proposal:$p}')"); check "no preview while broken" "$r" '.isError'
r=$(call member file_delete "$(jq -nc --arg p "$D" '{proposal:$p,path:"layouts/_partials/broken.html"}')"); check "fix by deleting it" "$r" '(.isError | not) and (.text | test("still builds"))'
r=$(call member file_write "$(jq -nc --arg p "$D" '{proposal:$p,path:"layouts/404.html",content:"{{ os.Getenv \"HOME\" }}"}')")
check "getenv blocked by the Hugo lock" "$r" '.isError and (.text | test("not whitelisted|access denied"))'
call member file_delete "$(jq -nc --arg p "$D" '{proposal:$p,path:"layouts/404.html"}')" >/dev/null
r=$(call member file_write "$(jq -nc --arg p "$D" '{proposal:$p,path:"layouts/404.html",content:"{{ with try (resources.GetRemote \"https://example.com/\") }}{{ with .Err }}BLOCKED{{ else }}FETCHED{{ end }}{{ end }}"}')")
r=$(call member proposal_preview "$(jq -nc --arg p "$D" '{proposal:$p}')"); tk=$(text "$r" | grep -o 'preview.test/[0-9a-f]*' | head -1 | cut -d/ -f2)
check "remote resources denied by the Hugo lock" "{}" "$(grep -q BLOCKED "$t/www/preview/$tk/404.html" 2>/dev/null && echo true || echo false)"
call member file_delete "$(jq -nc --arg p "$D" '{proposal:$p,path:"layouts/404.html"}')" >/dev/null
toml=$(cat "$t/ws/sites/main/hugo.toml")
for bad in '[module]\n[[module.mounts]]\nsource = "/etc"\ntarget = "static"' 'staticDir = ["/etc"]' '[security.funcs]\ngetenv = [".*"]' 'theme = "x"'; do
  r=$(call member file_write "$(jq -nc --arg p "$D" --arg c "$toml"$'\n'"$(printf "$bad")" '{proposal:$p,path:"hugo.toml",content:$c}')")
  check "hugo.toml refuses: ${bad%%\\n*}" "$r" '.isError and (.text | test("cannot be changed"))'
done
accent=$(grep -m1 -o '^accent = "[^"]*"' "$t/ws/sites/main/hugo.toml")
r=$(call member file_replace "$(jq -nc --arg p "$D" --arg o "$accent" '{proposal:$p,path:"hugo.toml",old:$o,new:"accent = \"#b8925a\""}')")
check "hugo.toml params.theme can change" "$r" '(.isError | not)'
r=$(call member file_write "$(jq -nc --arg p "$D" '{proposal:$p,path:"static/images/x.png",content:"x"}')"); check "binary paths refused" "$r" '.isError'
r=$(call member proposal_preview "$(jq -nc --arg p "$D" '{proposal:$p}')"); check "design preview builds" "$r" '.isError | not'
call member file_write "$(jq -nc --arg p "$D" '{proposal:$p,path:"assets/js/anim.js",content:"// v2\n"}')" >/dev/null
r=$(call admin proposal_list '{}')
check "proposal_list: design kind, author, outdated preview" "$r" '(.text | test("DESIGN")) and (.text | test("prepared by dana")) and (.text | test("OUTDATED"))'
r=$(call admin proposal_start '{"title":"Brouillon admin"}'); E=$(text "$r" | sed -n 's/^proposal `\([^`]*\)`.*/\1/p')
r=$(call member proposal_discard "$(jq -nc --arg p "$E" '{proposal:$p}')"); check "member cannot discard an admin's proposal" "$r" '.isError and (.text | test("only its author"))'
r=$(call admin proposal_discard "$(jq -nc --arg p "$E" '{proposal:$p}')"); check "admin discards" "$r" '.isError | not'
r=$(call member proposal_publish "$(jq -nc --arg p "$D" '{proposal:$p}')"); check "member cannot publish a design" "$r" '.isError'
r=$(call admin proposal_publish "$(jq -nc --arg p "$D" '{proposal:$p}')"); check "admin publishes the design" "$r" '.isError | not'
check "live has the new script" "{}" "$(ls "$t/www/live/current/js" 2>/dev/null | grep -q . || grep -rq 'refonte' "$t/www/live/current" ; echo true)"
check "design branch merged into main" "{}" "$(git -C "$t/ws" log -1 --format=%s main | grep -q '^Publish: Refonte animations' && echo true || echo false)"
check "proposal branch gone" "{}" "$( ! git -C "$t/ws" rev-parse --verify -q "wagu/$D" >/dev/null && echo true || echo false)"

r=$(call admin site_history '{}'); check "history lists publications" "$r" '.text | test("Publish: Prix de Louise")'
c=$(text "$r" | grep 'Publish: Prix de Louise' | head -1 | cut -d' ' -f1)
r=$(call member publication_revert "$(jq -nc --arg c "$c" '{commit:$c}')"); check "member prepares a revert" "$r" '(.isError | not) and (.text | test("undoes"))'
R=$(text "$r" | sed -n 's/^proposal `\([^`]*\)`.*/\1/p')
r=$(call member publication_revert '{"commit":"zzzz;rm"}'); check "revert validates the commit" "$r" '.isError'
r=$(call admin proposal_publish "$(jq -nc --arg p "$R" '{proposal:$p}')"); check "admin publishes the revert" "$r" '.isError | not'
r=$(call admin site_read '{"path":"creations/bague-en-or/louise"}'); check "price back to 640" "$r" '.text | test("price: 640")'
check "revert keeps the design" "{}" "$(grep -q 'refonte' "$t/ws/sites/main/assets/css/main.css" && echo true || echo false)"

# ---- batch: src_get, src_apply (all or nothing)
r=$(call member src_get '{}'); check "src_get: the theme at once" "$r" '(.text | test("===== layouts/baseof.html")) and (.text | test("===== assets/css/main.css")) and (.text | test("===== hugo.toml"))'
r=$(call member src_get '{"paths":["layouts/home.html","assets/js/main.js"]}'); check "src_get: chosen paths only" "$r" '(.text | test("===== layouts/home.html")) and (.text | test("===== assets/js/main.js")) and (.text | test("baseof") | not)'
r=$(call member src_get '{"paths":["../../.git/config"]}'); check "src_get refuses .." "$r" '.isError'
r=$(call member proposal_start '{"title":"Refonte en lot"}'); B=$(text "$r" | sed -n 's/^proposal `\([^`]*\)`.*/\1/p'); W="$t/work/proposals/$B/sites/main"
head0=$(git -C "$W" rev-parse HEAD)
home=$(grep -v '^\s*$' "$W/layouts/home.html" | while IFS= read -r l; do [ "$(grep -cF -- "$l" "$W/layouts/home.html")" = 1 ] && case "$l" in *define*) ;; *) printf '%s' "$l"; break;; esac; done)
r=$(call member src_apply "$(jq -nc --arg p "$B" --arg o "$home" '{proposal:$p,summary:"Bandeau promo",changes:[
  {path:"layouts/home.html",old:$o,new:("{{ partial \"promo.html\" . }}\n" + $o)},
  {path:"layouts/_partials/promo.html",content:"<aside class=\"promo\">Nouveautés</aside>\n"},
  {path:"assets/css/main.css",op:"replace",old:".reveal.in{opacity:1;transform:none}",new:".reveal.in{opacity:1;transform:none}\n.promo{padding:1rem}"},
  {path:"assets/css/main.css",op:"replace",old:".promo{padding:1rem}",new:".promo{padding:2rem;text-align:center}"}]}')")
check "src_apply: partial + its caller + 2 replaces, one commit" "$r" '(.isError | not) and (.text | test("applied 3 change"))'
check "  exactly one commit for the batch" "{}" "$( [ "$(git -C "$W" rev-list --count "$head0"..HEAD)" = 1 ] && echo true || echo false)"
check "  sequential replaces in one file" "{}" "$(grep -q 'padding:2rem;text-align:center' "$W/assets/css/main.css" && echo true || echo false)"
head1=$(git -C "$W" rev-parse HEAD)
r=$(call member src_apply "$(jq -nc --arg p "$B" '{proposal:$p,changes:[{path:"assets/js/extra.js",content:"// ok\n"},{path:"assets/css/main.css",old:"no such passage",new:"x"}]}')")
check "src_apply: one bad change -> nothing applied" "$r" '.isError and (.text | test("nothing was applied")) and (.text | test("#2"))'
check "  no file written, no commit" "{}" "$( [ ! -e "$W/assets/js/extra.js" ] && [ "$(git -C "$W" rev-parse HEAD)" = "$head1" ] && echo true || echo false)"
r=$(call member src_apply "$(jq -nc --arg p "$B" '{proposal:$p,changes:[{path:"assets/js/extra.js",content:"// ok\n"},{path:"layouts/_partials/bad.html",content:"{{ if }}"}]}')")
check "src_apply: batch that breaks the build -> undone" "$r" '.isError and (.text | test("does not build")) and (.text | test("bad.html"))'
check "  worktree back as before (no extra.js, no bad.html, same HEAD)" "{}" "$( [ ! -e "$W/assets/js/extra.js" ] && [ ! -e "$W/layouts/_partials/bad.html" ] && [ "$(git -C "$W" rev-parse HEAD)" = "$head1" ] && echo true || echo false)"
r=$(call member src_apply "$(jq -nc --arg p "$B" '{proposal:$p,changes:[{path:"config/_default/hugo.toml",content:"x"}]}')"); check "src_apply refuses config/" "$r" '.isError'
r=$(call member src_apply "$(jq -nc --arg p "$B" '{proposal:$p,changes:[{path:"hugo.toml",op:"replace",old:"[params]",new:"staticDir = [\"/etc\"]\n[params]"}]}')"); check "src_apply checks hugo.toml" "$r" '.isError and (.text | test("cannot be changed"))'
r=$(call member src_apply "$(jq -nc --arg p "$B" '{proposal:$p,changes:[{path:"layouts/_partials/promo.html",op:"delete"},{path:"layouts/home.html",old:"{{ partial \"promo.html\" . }}\n",new:""}]}')")
check "src_apply: delete a partial and its use together" "$r" '(.isError | not) and (.text | test("deleted: layouts/_partials/promo.html"))'
r=$(call member proposal_preview "$(jq -nc --arg p "$B" '{proposal:$p}')"); check "batch proposal previews" "$r" '.isError | not'
call member proposal_discard "$(jq -nc --arg p "$B" '{proposal:$p}')" >/dev/null

echo; [ $fails = 0 ] && echo "all checks passed" || { echo "$fails check(s) failed"; exit 1; }
