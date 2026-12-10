//! The sign-in's pages: the app's look (stack/brand: logo, Inter,
//! Space Grotesk, the WebUI's colour tokens, light and dark), served from
//! this binary (/assets/*), no script.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};

pub const LOGO: &[u8] = include_bytes!("../../brand/logo.svg");
pub const FAVICON: &[u8] = include_bytes!("../../brand/favicon.svg");
pub const INTER: &[u8] = include_bytes!("../../brand/fonts/inter-latin.woff2");
pub const GROTESK: &[u8] = include_bytes!("../../brand/fonts/space-grotesk-latin.woff2");

pub fn asset(name: &str) -> Response {
    let (body, ty): (&'static [u8], &str) = match name {
        "logo.svg" => (LOGO, "image/svg+xml"),
        "favicon.svg" => (FAVICON, "image/svg+xml"),
        "inter.woff2" => (INTER, "font/woff2"),
        "space-grotesk.woff2" => (GROTESK, "font/woff2"),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let mut r = body.into_response();
    r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_str(ty).unwrap());
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("public, max-age=86400"));
    r
}

pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

const CSS: &str = r#"
@font-face{font-family:"Inter";font-style:normal;font-weight:400 700;font-display:swap;src:url(/assets/inter.woff2) format("woff2")}
@font-face{font-family:"Space Grotesk";font-style:normal;font-weight:500 700;font-display:swap;src:url(/assets/space-grotesk.woff2) format("woff2")}
:root{color-scheme:light;
  --canvas:#fbfaf7;--surface:#fff;--soft:#f6f3ee;--muted-bg:#f0ebe3;--border:#e6e1d8;--border-strong:#d6cfc3;
  --text:#1a1d3a;--muted:#5b6075;--faint:#6e7288;
  --accent:#6d4ae8;--accent-strong:#5536c9;--accent-soft:#efebff;--accent-text:#6d4ae8;--on-accent:#fff;
  --danger-soft:#fdeaea;--danger-text:#c42b2b;--positive-soft:#e3f5e8;--positive-text:#1a7f37;
  --shadow:0 1px 2px rgba(26,29,58,.05),0 18px 40px -18px rgba(26,29,58,.18);
  --glow:rgba(124,92,255,.10);--logo-ring:transparent;
  --sans:"Inter",-apple-system,BlinkMacSystemFont,"Segoe UI","Noto Sans",Helvetica,Arial,sans-serif;
  --display:"Space Grotesk",var(--sans)}
@media (prefers-color-scheme:dark){:root{color-scheme:dark;
  --canvas:#12142a;--surface:#1a1d3a;--soft:#1e2142;--muted-bg:#262a4d;--border:#33375c;--border-strong:#454a73;
  --text:#f3f1ec;--muted:#a9adc4;--faint:#8589a3;
  --accent:#a08bff;--accent-strong:#b8a8ff;--accent-soft:rgba(160,139,255,.16);--accent-text:#b8a8ff;--on-accent:#12142a;
  --danger-soft:rgba(248,81,73,.15);--danger-text:#ff7b72;--positive-soft:rgba(63,185,80,.15);--positive-text:#5fd47a;
  --shadow:0 1px 2px rgba(0,0,0,.3),0 24px 48px -20px rgba(0,0,0,.55);--glow:rgba(160,139,255,.12);--logo-ring:rgba(243,241,236,.18)}}
*{box-sizing:border-box}
html{-webkit-text-size-adjust:100%}
body{margin:0;min-height:100vh;min-height:100dvh;display:flex;flex-direction:column;align-items:center;justify-content:center;
  padding:40px 20px;background:var(--canvas);color:var(--text);font:15px/1.55 var(--sans);
  background-image:radial-gradient(900px 520px at 50% -12%,var(--glow),transparent 70%);
  -webkit-font-smoothing:antialiased;text-rendering:optimizeLegibility}
.shell{width:100%;max-width:416px}
.brand{display:flex;align-items:center;justify-content:center;gap:10px;margin:0 0 28px;color:var(--text);text-decoration:none}
.brand img{width:36px;height:36px;border-radius:9px;display:block;box-shadow:0 0 0 1px var(--logo-ring)}
.brand span{font:600 21px/1 var(--display);letter-spacing:-.02em}
.card{background:var(--surface);border:1px solid var(--border);border-radius:16px;padding:32px;box-shadow:var(--shadow)}
h1{font:600 26px/1.2 var(--display);letter-spacing:-.02em;margin:0 0 8px}
.lede{margin:0 0 26px;color:var(--muted)}
.team{display:inline-flex;align-items:center;padding:1px 10px;border-radius:999px;background:var(--accent-soft);color:var(--accent-text);font-weight:600;white-space:nowrap}
.stack{display:flex;flex-direction:column;gap:10px}
.btn{position:relative;display:flex;align-items:center;justify-content:center;gap:10px;width:100%;min-height:48px;padding:0 18px;
  border-radius:10px;border:1px solid var(--border);background:var(--surface);color:var(--text);
  font:600 15px/1 var(--sans);text-decoration:none;cursor:pointer;
  transition:background-color .15s,border-color .15s,box-shadow .15s,transform .06s}
.btn:hover{background:var(--soft);border-color:var(--border-strong)}
.btn:active{transform:translateY(1px)}
.btn:focus-visible,.link:focus-visible,summary:focus-visible,input:focus-visible{outline:2px solid var(--accent);outline-offset:2px}
.btn.primary{background:var(--accent);border-color:var(--accent);color:var(--on-accent);box-shadow:0 1px 2px rgba(26,29,58,.12)}
.btn.primary:hover{background:var(--accent-strong);border-color:var(--accent-strong)}
.btn.ink{background:var(--text);border-color:var(--text);color:var(--canvas)}
.btn.ink:hover{opacity:.9;background:var(--text);border-color:var(--text)}
.btn .mark{width:20px;height:20px;flex:none}
.divider{display:flex;align-items:center;gap:12px;margin:22px 0 18px;color:var(--faint);font-size:13px}
.divider::before,.divider::after{content:"";flex:1;height:1px;background:var(--border)}
details summary{list-style:none;display:flex;align-items:center;justify-content:center;gap:8px;cursor:pointer;
  color:var(--muted);font-weight:600;border-radius:10px;padding:8px;transition:color .15s}
details summary::-webkit-details-marker{display:none}
details summary:hover{color:var(--text)}
details summary svg{transition:transform .2s}
details[open] summary svg{transform:rotate(180deg)}
details[open] summary{margin-bottom:14px}
form{display:flex;flex-direction:column;gap:14px}
label{display:flex;flex-direction:column;gap:6px;font-size:13px;font-weight:600;color:var(--text)}
input{height:46px;padding:0 14px;border-radius:10px;border:1px solid var(--border);background:var(--surface);color:var(--text);
  font:15px var(--sans);transition:border-color .15s,box-shadow .15s}
input:hover{border-color:var(--border-strong)}
input:focus{outline:none;border-color:var(--accent);box-shadow:0 0 0 3px var(--accent-soft)}
.alert{display:flex;gap:10px;align-items:flex-start;padding:12px 14px;margin:0 0 20px;border-radius:10px;
  background:var(--danger-soft);color:var(--danger-text);font-size:14px;line-height:1.45}
.alert svg{flex:none;margin-top:1px}
.state{width:52px;height:52px;border-radius:14px;display:grid;place-items:center;margin:0 0 20px;background:var(--accent-soft);color:var(--accent-text)}
.state.ok{background:var(--positive-soft);color:var(--positive-text)}
.state.no{background:var(--danger-soft);color:var(--danger-text)}
.account{display:flex;align-items:center;gap:12px;padding:12px 14px;margin:0 0 22px;border:1px solid var(--border);border-radius:12px;background:var(--soft)}
.avatar{width:34px;height:34px;border-radius:50%;display:grid;place-items:center;flex:none;background:var(--text);color:var(--canvas);font:600 14px var(--display)}
.account .who{min-width:0}
.account .who b{display:block;font-weight:600;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.account .who span{display:block;color:var(--faint);font-size:13px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.teams{display:flex;flex-direction:column;gap:10px}
.tl{display:flex;align-items:center;gap:14px;padding:14px 16px;border:1px solid var(--border);border-radius:12px;color:var(--text);text-decoration:none;
  transition:background-color .15s,border-color .15s,transform .06s}
.tl:hover{background:var(--soft);border-color:var(--border-strong)}
.tl:active{transform:translateY(1px)}
.tl:focus-visible{outline:2px solid var(--accent);outline-offset:2px}
.tl .ini{width:38px;height:38px;border-radius:10px;display:grid;place-items:center;flex:none;background:var(--accent-soft);color:var(--accent-text);font:600 16px var(--display)}
.tl .txt{flex:1;min-width:0}
.tl .txt b{display:block;font-weight:600}
.tl .txt span{display:block;color:var(--faint);font-size:13px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.tl .go{color:var(--faint);flex:none}
.tl.dim .ini{background:var(--muted-bg);color:var(--muted)}
.section{display:flex;align-items:center;gap:8px;margin:26px 0 12px;font-size:13px;font-weight:600;color:var(--muted)}
.badge{display:inline-flex;padding:1px 8px;border-radius:999px;background:var(--text);color:var(--canvas);font-size:11px;font-weight:600;letter-spacing:.02em}
.foot{margin:22px 0 0;text-align:center;color:var(--faint);font-size:13px}
.foot a,.link{color:var(--muted);font-weight:600;text-decoration:none;border-radius:6px}
.foot a:hover,.link:hover{color:var(--text);text-decoration:underline;text-underline-offset:3px}
.note{margin:22px 0 0;color:var(--faint);font-size:13px;text-align:center}
body.wide{justify-content:flex-start;padding:28px 24px 32px}
.shell.wide{max-width:1240px}
.shell.wide .brand{justify-content:flex-start;margin:0 0 18px}
.shell.wide .card{padding:0;overflow:hidden}
.tl.sa .ini{background:var(--text);color:var(--canvas)}
.adm{display:grid;grid-template-columns:264px minmax(0,1fr);min-height:680px}
.side{border-right:1px solid var(--border);background:var(--soft);padding:22px 14px 18px;display:flex;flex-direction:column;gap:3px}
.side h2{display:flex;justify-content:space-between;align-items:center;margin:0 10px 10px;font:600 12px var(--sans);letter-spacing:.06em;text-transform:uppercase;color:var(--faint)}
.si{display:flex;align-items:center;gap:11px;padding:9px 10px;border:1px solid transparent;border-radius:10px;color:var(--text);text-decoration:none;transition:background-color .15s,border-color .15s}
.si:hover{background:var(--surface)}
.si:focus-visible{outline:2px solid var(--accent);outline-offset:1px}
.si.on{background:var(--surface);border-color:var(--border);box-shadow:0 1px 2px rgba(26,29,58,.07)}
.si .ini{width:32px;height:32px;border-radius:9px;display:grid;place-items:center;flex:none;background:var(--muted-bg);color:var(--muted);font:600 14px var(--display)}
.si.on .ini{background:var(--accent-soft);color:var(--accent-text)}
.si .txt{min-width:0;flex:1}
.si .txt b{display:block;font-size:14px;font-weight:600;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.si .txt span{display:flex;align-items:center;gap:6px;color:var(--faint);font-size:12px;white-space:nowrap}
.dot{width:7px;height:7px;border-radius:50%;flex:none;background:var(--positive-text)}
.dot.low{background:#d08700}.dot.out{background:var(--danger-text)}.dot.na{background:var(--border-strong)}
.tot{margin:auto 0 0;padding:16px 10px 0;border-top:1px solid var(--border)}
.tot h2{margin:0 0 8px}
.tot div{display:flex;justify-content:space-between;gap:10px;padding:3px 0;font-size:13px;color:var(--muted)}
.tot b{color:var(--text);font-weight:600;font-variant-numeric:tabular-nums}
.main{padding:28px 32px 32px;min-width:0}
.head{display:flex;align-items:center;gap:16px;flex-wrap:wrap;margin:0 0 22px}
.head .ini{width:52px;height:52px;border-radius:14px;display:grid;place-items:center;flex:none;background:var(--accent-soft);color:var(--accent-text);font:600 22px var(--display)}
.head h1{margin:0 0 2px}
.head .sub{display:flex;align-items:center;gap:8px;flex-wrap:wrap;color:var(--faint);font-size:13px}
.chips{display:flex;gap:8px;flex-wrap:wrap;margin-left:auto}
.chip{display:inline-flex;align-items:center;gap:6px;height:32px;padding:0 12px;border:1px solid var(--border);border-radius:999px;background:var(--surface);color:var(--text);font-size:13px;font-weight:600;text-decoration:none;transition:background-color .15s,border-color .15s}
.chip:hover{background:var(--soft);border-color:var(--border-strong)}
.chip:focus-visible{outline:2px solid var(--accent);outline-offset:2px}
.chip svg{color:var(--faint)}
.flash{display:flex;gap:10px;align-items:center;padding:12px 14px;margin:0 0 20px;border-radius:10px;background:var(--positive-soft);color:var(--positive-text);font-size:14px}
.stats{display:grid;grid-template-columns:repeat(4,1fr);gap:12px;margin:0 0 14px}
.stats>div{border:1px solid var(--border);border-radius:12px;padding:14px 16px;background:var(--soft);min-width:0}
.stats span{display:block;font-size:12px;font-weight:600;color:var(--muted)}
.stats b{display:block;font:600 24px/1.3 var(--display);margin:4px 0 2px;font-variant-numeric:tabular-nums}
.stats b.lv-low{color:#b26a00}.stats b.lv-out{color:var(--danger-text)}
.stats small{display:block;color:var(--faint);font-size:12px}
.gauge{display:block;height:5px;border-radius:3px;background:var(--muted-bg);margin:6px 0 7px;overflow:hidden}
.gauge i{display:block;height:100%;border-radius:3px;background:var(--accent)}
.panels{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:14px}
.panel{border:1px solid var(--border);border-radius:14px;padding:18px 20px;background:var(--surface);min-width:0}
.panel.full{grid-column:1/-1}
.panel h2{display:flex;align-items:center;gap:8px;margin:0 0 4px;font:600 16px/1.3 var(--display)}
.panel h2 .n{margin-left:auto;color:var(--faint);font:500 13px var(--sans)}
.hint{margin:0 0 14px;color:var(--faint);font-size:13px}
.row{display:flex;gap:8px;flex-wrap:wrap;align-items:flex-end}
form.inline{flex-direction:row;align-items:flex-end;gap:8px;flex-wrap:wrap}
form.inline label{font-size:12px}
form.inline input{width:120px;height:40px}
.btn.sm{width:auto;min-height:40px;padding:0 16px;font-size:14px}
.quick{margin:0 0 12px}
select{height:40px;padding:0 10px;border-radius:10px;border:1px solid var(--border);background:var(--surface);color:var(--text);font:14px var(--sans);min-width:0;width:100%}
select:focus{outline:none;border-color:var(--accent);box-shadow:0 0 0 3px var(--accent-soft)}
form.inline label.grow{flex:1 1 200px}
.mname{font:600 19px/1.3 var(--display);margin:6px 0 2px}
.mnote{color:var(--muted);font-size:13px;margin:0 0 14px}
.tags{display:flex;gap:6px;flex-wrap:wrap;margin:0 0 14px}
.tag{display:inline-flex;padding:2px 8px;border-radius:6px;background:var(--muted-bg);color:var(--muted);font-size:12px;font-weight:600}
.kv{display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:10px;margin:4px 0 14px}
.kv div{padding:10px 12px;border-radius:10px;background:var(--soft)}
.kv span{display:block;color:var(--faint);font-size:12px;font-weight:600}
.kv b{display:block;font:600 17px/1.4 var(--display);font-variant-numeric:tabular-nums}
.empty{margin:0;color:var(--faint);font-size:14px}
table{width:100%;border-collapse:collapse;font-size:14px}
th{text-align:left;font-size:12px;font-weight:600;color:var(--muted);padding:6px 8px;border-bottom:1px solid var(--border);white-space:nowrap}
td{padding:9px 8px;border-bottom:1px solid var(--border);vertical-align:top}
tr:last-child td{border-bottom:0}
td.who span,td .s{display:block;color:var(--faint);font-size:12px}
td.when{white-space:nowrap;color:var(--muted);font-variant-numeric:tabular-nums}
code{font:13px ui-monospace,SFMono-Regular,Menlo,monospace}
form.mini{display:inline}
.acts{text-align:right;white-space:nowrap}
.acts .link{border:0;background:none;padding:2px 6px;font:600 13px var(--sans);cursor:pointer;color:var(--muted)}
.acts .link:hover{color:var(--text)}
.acts .link.danger:hover{color:var(--danger,#b42318)}
.acts .link[disabled],.btn[disabled]{opacity:.45;cursor:not-allowed}
form.inline.add{margin-top:14px}
form.inline.add input{width:100%}
form.inline.add select{width:auto}
.panel form.inline + form.inline{margin-top:8px}
.flash.run{background:var(--accent-soft);color:var(--text)}
.flash.run .log{display:block;margin-top:6px;color:var(--muted);font:12px/1.5 ui-monospace,monospace}
.spin{flex:none;width:16px;height:16px;border-radius:50%;border:2px solid var(--accent-soft);border-top-color:var(--accent);animation:spin .8s linear infinite}
@keyframes spin{to{transform:rotate(360deg)}}
.stats.one{grid-template-columns:1fr}
.pill{display:inline-flex;padding:1px 8px;border-radius:999px;background:var(--accent-soft);color:var(--accent-text);font-size:12px;font-weight:600}
.pill.pos{background:var(--positive-soft);color:var(--positive-text)}
.pill.grey{background:var(--muted-bg);color:var(--muted)}
.tbl{overflow-x:auto}
.shell.wide:has(.solo){max-width:1040px}
.packs{display:grid;grid-template-columns:repeat(auto-fill,minmax(130px,1fr));gap:10px}
.packs form{display:block}
.pack{display:flex;flex-direction:column;align-items:flex-start;gap:2px;width:100%;padding:14px 16px;border:1px solid var(--border);border-radius:12px;background:var(--surface);color:var(--text);font:inherit;text-align:left;cursor:pointer;transition:background-color .15s,border-color .15s,transform .06s}
.pack:hover{border-color:var(--accent);background:var(--accent-soft)}
.pack:active{transform:translateY(1px)}
.pack:focus-visible{outline:2px solid var(--accent);outline-offset:2px}
.pack b{font:600 20px/1.3 var(--display)}
.pack span{color:var(--muted);font-size:13px;font-weight:600}
@media (max-width:1060px){.stats{grid-template-columns:repeat(2,1fr)}.kv{grid-template-columns:repeat(2,minmax(0,1fr))}}
@media (max-width:860px){.adm{grid-template-columns:1fr;min-height:0}.side{border-right:0;border-bottom:1px solid var(--border);flex-direction:row;overflow-x:auto;padding:12px;gap:6px}.side h2,.tot{display:none}.si{flex:none}.si .txt b{max-width:150px}.panels{grid-template-columns:1fr}.main{padding:22px 18px 24px}.chips{margin-left:0;width:100%}}
@media (max-width:480px){body.wide{padding:16px 10px 24px}.stats b{font-size:20px}.hide-sm{display:none}}
@media (max-width:480px){body{padding:24px 14px;justify-content:flex-start}.brand{margin:8px 0 22px}.card{padding:26px 22px;border-radius:14px}h1{font-size:23px}}
@media (prefers-reduced-motion:reduce){*{transition:none!important}}
"#;

pub fn page(status: StatusCode, title: &str, card: &str, foot: &str) -> Response {
    page_to(status, title, card, foot, "")
}

/// A page whose form ends on another origin (`form_to`: the team's chat):
/// browsers apply form-action to every redirect after the submit.
pub fn page_to(status: StatusCode, title: &str, card: &str, foot: &str, form_to: &str) -> Response {
    render(status, title, card, foot, form_to, false)
}

/// Any page; `refresh`: reloads itself every so many seconds (a task runs).
pub fn page_full(status: StatusCode, title: &str, card: &str, foot: &str, form_to: &str, wide: bool, refresh: Option<u32>) -> Response {
    render_r(status, title, card, foot, form_to, wide, refresh)
}

fn render(status: StatusCode, title: &str, card: &str, foot: &str, form_to: &str, wide: bool) -> Response {
    render_r(status, title, card, foot, form_to, wide, None)
}

fn render_r(status: StatusCode, title: &str, card: &str, foot: &str, form_to: &str, wide: bool, refresh: Option<u32>) -> Response {
    let html = format!(
        r#"<!DOCTYPE html><html lang="fr"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">{refresh}
<meta name="robots" content="noindex"><meta name="color-scheme" content="light dark">
<title>{title} · wagudesk</title><link rel="icon" href="/assets/favicon.svg" type="image/svg+xml">
<link rel="preload" href="/assets/inter.woff2" as="font" type="font/woff2" crossorigin>
<style>{CSS}</style></head><body class="{bw}"><div class="shell{wide}">
<a class="brand" href="/" aria-label="wagudesk"><img src="/assets/logo.svg" alt=""><span>wagudesk</span></a>
<main class="card">{card}</main>{foot}</div></body></html>"#,
        title = esc(title),
        wide = if wide { " wide" } else { "" },
        bw = if wide { "wide" } else { "" },
        refresh = refresh.map(|s| format!("<meta http-equiv=\"refresh\" content=\"{s}\">")).unwrap_or_default(),
    );
    let mut r = (status, html).into_response();
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    let to = if form_to.is_empty() { String::new() } else { format!(" {form_to}") };
    let csp = format!("default-src 'none'; style-src 'unsafe-inline'; font-src 'self'; img-src 'self'; form-action 'self'{to}; frame-ancestors 'none'; base-uri 'none'");
    h.insert("Content-Security-Policy", HeaderValue::from_str(&csp).unwrap_or(HeaderValue::from_static("default-src 'none'")));
    h.insert("Referrer-Policy", HeaderValue::from_static("no-referrer"));
    h.insert("X-Content-Type-Options", HeaderValue::from_static("nosniff"));
    r
}

// ---------- pieces ----------

pub fn alert(msg: &str) -> String {
    format!(r#"<div class="alert" role="alert"><svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="10"/><path d="M12 8v4M12 16h.01"/></svg><span>{msg}</span></div>"#)
}

/// The first letter, for an avatar or a team's tile.
pub fn initial(s: &str) -> String {
    s.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".into())
}

pub fn account(name: &str, email: &str) -> String {
    let who = if name.is_empty() { email } else { name };
    let sub = if name.is_empty() { String::new() } else { format!("<span>{}</span>", esc(email)) };
    format!(r#"<div class="account"><div class="avatar" aria-hidden="true">{}</div><div class="who"><b>{}</b>{sub}</div></div>"#, esc(&initial(who)), esc(who))
}

pub fn team_link(href: &str, name: &str, host: &str, dim: bool) -> String {
    format!(
        r#"<a class="tl{}" href="{}"><span class="ini" aria-hidden="true">{}</span><span class="txt"><b>{}</b><span>{}</span></span><svg class="go" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 12h14M13 6l6 6-6 6"/></svg></a>"#,
        if dim { " dim" } else { "" },
        esc(href),
        esc(&initial(name)),
        esc(name),
        esc(host)
    )
}

/// The superadmin page, as a row like the teams' (home page).
pub fn admin_link(teams: usize) -> String {
    format!(
        r#"<a class="tl sa" href="/admin"><span class="ini" aria-hidden="true">{ICON_PANEL}</span><span class="txt"><b>Administration</b><span>{teams} équipe{s} · crédit IA, modèles, membres</span></span><svg class="go" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 12h14M13 6l6 6-6 6"/></svg></a>"#,
        s = if teams > 1 { "s" } else { "" }
    )
}

/// A team's page, for its admins (home page).
pub fn manage_link(id: &str, name: &str) -> String {
    format!(
        r#"<a class="tl sa" href="/team/{}"><span class="ini" aria-hidden="true">{ICON_PANEL}</span><span class="txt"><b>Gérer {}</b><span>crédit IA, modèle, achats, membres</span></span><svg class="go" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 12h14M13 6l6 6-6 6"/></svg></a>"#,
        esc(id),
        esc(name)
    )
}

pub fn provider_mark(id: &str) -> &'static str {
    match id {
        "google" => r##"<svg class="mark" viewBox="0 0 48 48" aria-hidden="true"><path fill="#EA4335" d="M24 9.5c3.54 0 6.71 1.22 9.21 3.6l6.85-6.85C35.9 2.38 30.47 0 24 0 14.62 0 6.51 5.38 2.56 13.22l7.98 6.19C12.43 13.72 17.74 9.5 24 9.5z"/><path fill="#4285F4" d="M46.98 24.55c0-1.57-.15-3.09-.38-4.55H24v9.02h12.94c-.58 2.96-2.26 5.48-4.78 7.18l7.73 6c4.51-4.18 7.09-10.36 7.09-17.65z"/><path fill="#FBBC05" d="M10.53 28.59c-.48-1.45-.76-2.99-.76-4.59s.27-3.14.76-4.59l-7.98-6.19C.92 16.46 0 20.12 0 24c0 3.88.92 7.54 2.56 10.78l7.97-6.19z"/><path fill="#34A853" d="M24 48c6.48 0 11.93-2.13 15.89-5.81l-7.73-6c-2.15 1.45-4.92 2.3-8.16 2.3-6.26 0-11.57-4.22-13.47-9.91l-7.98 6.19C6.51 42.62 14.62 48 24 48z"/></svg>"##,
        _ => r#"<svg class="mark" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="8" r="4"/><path d="M4 21c0-4 3.6-7 8-7s8 3 8 7"/></svg>"#,
    }
}

pub const ICON_LOCK: &str = r#"<svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="4" y="11" width="16" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/></svg>"#;
pub const ICON_CHECK: &str = r#"<svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M20 6 9 17l-5-5"/></svg>"#;
pub const ICON_WARN: &str = r#"<svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M10.3 3.9 1.8 18a2 2 0 0 0 1.7 3h17a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0z"/><path d="M12 9v4M12 17h.01"/></svg>"#;
pub const ICON_CHECK_SM: &str = r#"<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M20 6 9 17l-5-5"/></svg>"#;
pub const ICON_PANEL: &str = r#"<svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="3" width="18" height="18" rx="3"/><path d="M9 3v18M13 8h4M13 12h4M13 16h2"/></svg>"#;
pub const ICON_EXT: &str = r#"<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M14 4h6v6M20 4l-9 9M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5"/></svg>"#;
pub const ICON_CHEVRON: &str = r#"<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m6 9 6 6 6-6"/></svg>"#;
