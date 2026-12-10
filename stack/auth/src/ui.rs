//! The sign-in's pages: the app's look (stack/gateway/brand: logo, Inter,
//! Space Grotesk, the WebUI's colour tokens, light and dark), served from
//! this binary (/assets/*), no script.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};

pub const LOGO: &[u8] = include_bytes!("../../gateway/brand/logo.svg");
pub const FAVICON: &[u8] = include_bytes!("../../gateway/brand/favicon.svg");
pub const INTER: &[u8] = include_bytes!("../../gateway/brand/fonts/inter-latin.woff2");
pub const GROTESK: &[u8] = include_bytes!("../../gateway/brand/fonts/space-grotesk-latin.woff2");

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
@media (max-width:480px){body{padding:24px 14px;justify-content:flex-start}.brand{margin:8px 0 22px}.card{padding:26px 22px;border-radius:14px}h1{font-size:23px}}
@media (prefers-reduced-motion:reduce){*{transition:none!important}}
"#;

pub fn page(status: StatusCode, title: &str, card: &str, foot: &str) -> Response {
    page_to(status, title, card, foot, "")
}

/// A page whose form ends on another origin (`form_to`: the team's chat):
/// browsers apply form-action to every redirect after the submit.
pub fn page_to(status: StatusCode, title: &str, card: &str, foot: &str, form_to: &str) -> Response {
    let html = format!(
        r#"<!DOCTYPE html><html lang="fr"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="robots" content="noindex"><meta name="color-scheme" content="light dark">
<title>{title} · wagudesk</title><link rel="icon" href="/assets/favicon.svg" type="image/svg+xml">
<link rel="preload" href="/assets/inter.woff2" as="font" type="font/woff2" crossorigin>
<style>{CSS}</style></head><body><div class="shell">
<a class="brand" href="/" aria-label="wagudesk"><img src="/assets/logo.svg" alt=""><span>wagudesk</span></a>
<main class="card">{card}</main>{foot}</div></body></html>"#,
        title = esc(title),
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

pub fn provider_mark(id: &str) -> &'static str {
    match id {
        "google" => r##"<svg class="mark" viewBox="0 0 48 48" aria-hidden="true"><path fill="#EA4335" d="M24 9.5c3.54 0 6.71 1.22 9.21 3.6l6.85-6.85C35.9 2.38 30.47 0 24 0 14.62 0 6.51 5.38 2.56 13.22l7.98 6.19C12.43 13.72 17.74 9.5 24 9.5z"/><path fill="#4285F4" d="M46.98 24.55c0-1.57-.15-3.09-.38-4.55H24v9.02h12.94c-.58 2.96-2.26 5.48-4.78 7.18l7.73 6c4.51-4.18 7.09-10.36 7.09-17.65z"/><path fill="#FBBC05" d="M10.53 28.59c-.48-1.45-.76-2.99-.76-4.59s.27-3.14.76-4.59l-7.98-6.19C.92 16.46 0 20.12 0 24c0 3.88.92 7.54 2.56 10.78l7.97-6.19z"/><path fill="#34A853" d="M24 48c6.48 0 11.93-2.13 15.89-5.81l-7.73-6c-2.15 1.45-4.92 2.3-8.16 2.3-6.26 0-11.57-4.22-13.47-9.91l-7.98 6.19C6.51 42.62 14.62 48 24 48z"/></svg>"##,
        _ => r#"<svg class="mark" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="8" r="4"/><path d="M4 21c0-4 3.6-7 8-7s8 3 8 7"/></svg>"#,
    }
}

pub const ICON_LOCK: &str = r#"<svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="4" y="11" width="16" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/></svg>"#;
pub const ICON_CHECK: &str = r#"<svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M20 6 9 17l-5-5"/></svg>"#;
pub const ICON_WARN: &str = r#"<svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M10.3 3.9 1.8 18a2 2 0 0 0 1.7 3h17a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0z"/><path d="M12 9v4M12 17h.01"/></svg>"#;
pub const ICON_CHEVRON: &str = r#"<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m6 9 6 6 6-6"/></svg>"#;
