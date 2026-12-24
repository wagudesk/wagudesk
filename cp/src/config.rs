//! wgd's configuration: the product's `wagudesk.toml` (the repository's
//! root: generic defaults) merged with a deployment's own
//! (`--deployment <dir>` / `WGD_DEPLOYMENT`: `<dir>/wagudesk.toml`), table
//! by table, key by key; arrays (and arrays of tables) are replaced, not
//! merged (docs/developers/deployments.md, docs/operations/configuration.md).
//!
//! The server (`[server] local`) reads its single rendered file
//! (`wgd server install config`, made from the merged one): a deployment
//! given there is ignored.

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use toml_edit::{DocumentMut, Item, Table, TableLike};

use crate::Config;

/// The configuration as wgd uses it.
pub struct Loaded {
    pub cfg: Config,
    /// The merged file (comments kept): what the server's wagudesk.toml is
    /// rendered from.
    pub text: String,
    /// The deployment's directory, when one was merged.
    pub deployment: Option<PathBuf>,
}

/// The secret paths that default under `[gopass] prefix`: (table path, key,
/// the default's path under the prefix).
pub const SECRET_DEFAULTS: &[(&[&str], &str, &str)] = &[
    (&["github"], "token_gopass", "github/token"),
    (&["llm", "openrouter"], "management_key_gopass", "openrouter/management-key"),
    (&["llm"], "api_key_gopass", "llm/api-key"),
    (&["llm", "openrouter"], "stripe_key_gopass", "stripe"),
    (&["llm", "openrouter"], "stripe_webhook_gopass", "stripe-webhook"),
];

/// The product's file, then the deployment's (if any, not on the server).
pub fn load(root: &Path, deployment: Option<PathBuf>) -> Result<Loaded> {
    let product_path = root.join("wagudesk.toml");
    let product = std::fs::read_to_string(&product_path).with_context(|| format!("read {}", product_path.display()))?;
    let mut doc: DocumentMut = product.parse().with_context(|| format!("parse {}", product_path.display()))?;
    let on_server = doc.get("server").and_then(|s| s.get("local")).and_then(Item::as_bool).unwrap_or(false);
    let deployment = deployment.filter(|d| !d.as_os_str().is_empty()).filter(|_| !on_server);
    if let Some(d) = &deployment {
        let path = d.join("wagudesk.toml");
        if !path.is_file() {
            bail!("deployment {}: no wagudesk.toml there (--deployment / WGD_DEPLOYMENT)", d.display());
        }
        let text = std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
        let dep: DocumentMut = text.parse().with_context(|| format!("parse {}", path.display()))?;
        merge(&mut doc, dep);
    }
    let text = doc.to_string();
    let mut cfg: Config = toml::from_str(&text).with_context(|| match &deployment {
        Some(d) => format!("parse wagudesk.toml (product) + {}/wagudesk.toml (deployment)", d.display()),
        None => "parse wagudesk.toml".to_string(),
    })?;
    fill_defaults(&mut cfg);
    Ok(Loaded { cfg, text, deployment })
}

/// The deployment's file over the product's: tables merged key by key,
/// anything else (values, arrays, arrays of tables) replaced. The
/// deployment's new tables come after the product's.
pub fn merge(product: &mut DocumentMut, mut dep: DocumentMut) {
    let off = max_position(product.as_table()) + 1;
    shift(dep.as_table_mut(), off);
    merge_table(product.as_table_mut(), dep.as_table());
}

fn merge_table(dst: &mut dyn TableLike, src: &dyn TableLike) {
    for (k, item) in src.iter() {
        let both_tables = item.is_table_like() && dst.get(k).is_some_and(Item::is_table_like);
        if both_tables {
            let d = dst.get_mut(k).and_then(Item::as_table_like_mut).expect("table");
            merge_table(d, item.as_table_like().expect("table"));
        } else if let Some(d) = dst.get_mut(k) {
            // Keeps the product's key (its comments), takes the deployment's value.
            *d = item.clone();
        } else {
            dst.insert(k, item.clone());
            // The deployment's comments over the key.
            if let (Some(mut dk), Some((sk, _))) = (dst.key_mut(k), src.get_key_value(k)) {
                *dk.leaf_decor_mut() = sk.leaf_decor().clone();
                *dk.dotted_decor_mut() = sk.dotted_decor().clone();
            }
        }
    }
}

fn max_position(t: &Table) -> usize {
    let mut m = t.position().unwrap_or(0);
    for (_, item) in t.iter() {
        match item {
            Item::Table(t) => m = m.max(max_position(t)),
            Item::ArrayOfTables(a) => a.iter().for_each(|t| m = m.max(max_position(t))),
            _ => {}
        }
    }
    m
}

fn shift(t: &mut Table, off: usize) {
    if let Some(p) = t.position() {
        t.set_position(p + off);
    }
    for (_, item) in t.iter_mut() {
        match item {
            Item::Table(t) => shift(t, off),
            Item::ArrayOfTables(a) => a.iter_mut().for_each(|t| shift(t, off)),
            _ => {}
        }
    }
}

/// `<prefix>/<rest>`.
pub fn default_secret(prefix: &str, rest: &str) -> String {
    format!("{}/{rest}", prefix.trim_end_matches('/'))
}

/// The secret paths left empty: their defaults under `[gopass] prefix`.
pub fn fill_defaults(cfg: &mut Config) {
    let p = cfg.gopass.prefix.clone();
    let d = |rest: &str| default_secret(&p, rest);
    if cfg.github.token_gopass.is_empty() {
        cfg.github.token_gopass = d("github/token");
    }
    if cfg.llm.api_key_gopass.as_deref().is_none_or(str::is_empty) {
        cfg.llm.api_key_gopass = Some(d("llm/api-key"));
    }
    if let Some(o) = cfg.llm.openrouter.as_mut() {
        for (field, rest) in [
            (&mut o.management_key_gopass, "openrouter/management-key"),
            (&mut o.stripe_key_gopass, "stripe"),
            (&mut o.stripe_webhook_gopass, "stripe-webhook"),
        ] {
            if field.is_empty() {
                *field = d(rest);
            }
        }
    }
}

/// `wgd config show`: the merged configuration as wgd resolves it (keys
/// sorted, no comments; the secret paths with their defaults filled in).
/// No secret in it: wagudesk.toml holds paths only.
pub fn show(text: &str, cfg: &Config) -> Result<String> {
    let mut v: toml::Table = toml::from_str(text)?;
    let resolved: [(&[&str], &str, Option<String>); 5] = [
        (&["github"], "token_gopass", Some(cfg.github.token_gopass.clone())),
        (&["llm"], "api_key_gopass", cfg.llm.api_key_gopass.clone()),
        (&["llm", "openrouter"], "management_key_gopass", cfg.llm.openrouter.as_ref().map(|o| o.management_key_gopass.clone())),
        (&["llm", "openrouter"], "stripe_key_gopass", cfg.llm.openrouter.as_ref().map(|o| o.stripe_key_gopass.clone())),
        (&["llm", "openrouter"], "stripe_webhook_gopass", cfg.llm.openrouter.as_ref().map(|o| o.stripe_webhook_gopass.clone())),
    ];
    for (tables, key, val) in resolved {
        let Some(val) = val else { continue };
        if let Some(t) = table_at(&mut v, tables) {
            t.insert(key.to_string(), toml::Value::String(val));
        }
    }
    Ok(toml::to_string(&v)?)
}

fn table_at<'a>(t: &'a mut toml::Table, path: &[&str]) -> Option<&'a mut toml::Table> {
    let mut t = t;
    for n in path {
        t = t.get_mut(*n)?.as_table_mut()?;
    }
    Some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn merged(product: &str, dep: &str) -> DocumentMut {
        let mut p: DocumentMut = product.parse().unwrap();
        merge(&mut p, dep.parse().unwrap());
        p
    }
    fn value(d: &DocumentMut) -> toml::Table {
        toml::from_str(&d.to_string()).unwrap()
    }

    #[test]
    fn merge_key_by_key_arrays_replaced() {
        let d = merged(
            "# product\n[deploy]\ndir = \"/opt/wagudesk\" # default\nkeep_images = 2\n\n[auth]\nproviders = [\"a\", \"b\"]\n\n[[llm.openrouter.packs]]\nname = \"10\"\n\n[[llm.openrouter.packs]]\nname = \"25\"\n",
            "[deploy]\n# my server\nssh = \"srv\"\nkeep_images = 5\n\n[auth]\nproviders = [\"c\"]\n\n[[llm.openrouter.packs]]\nname = \"99\"\n\n[server]\nlocal = false\n",
        );
        let v = value(&d);
        assert_eq!(v["deploy"]["dir"].as_str(), Some("/opt/wagudesk"));
        assert_eq!(v["deploy"]["ssh"].as_str(), Some("srv"));
        assert_eq!(v["deploy"]["keep_images"].as_integer(), Some(5));
        assert_eq!(v["auth"]["providers"].as_array().unwrap().len(), 1);
        let packs = v["llm"]["openrouter"]["packs"].as_array().unwrap();
        assert_eq!(packs.len(), 1);
        assert_eq!(packs[0]["name"].as_str(), Some("99"));
        assert!(v.contains_key("server"));
        let s = d.to_string();
        assert!(s.starts_with("# product\n") && s.contains("# my server\nssh = \"srv\"") && s.contains("# default"), "{s}");
    }

    #[test]
    fn merge_nested_and_inline_tables() {
        let d = merged(
            "[llm]\nmodel = \"m\"\n\n[llm.openrouter]\nmonthly_usd = 10\nmax_credit_usd = 50\n\n[llm.openrouter.preset]\nslug = \"s\"\nmodel = \"x\"\n",
            "[llm.openrouter]\nmanagement_key_gopass = \"me/mk\"\npreset = { model = \"y\" }\n\n[github.app]\nid = 1\n",
        );
        let v = value(&d);
        assert_eq!(v["llm"]["model"].as_str(), Some("m"));
        assert_eq!(v["llm"]["openrouter"]["monthly_usd"].as_integer(), Some(10));
        assert_eq!(v["llm"]["openrouter"]["management_key_gopass"].as_str(), Some("me/mk"));
        assert_eq!(v["llm"]["openrouter"]["preset"]["slug"].as_str(), Some("s"));
        assert_eq!(v["llm"]["openrouter"]["preset"]["model"].as_str(), Some("y"));
        assert_eq!(v["github"]["app"]["id"].as_integer(), Some(1));
    }

    #[test]
    fn a_value_replaces_a_table_and_back() {
        let v = value(&merged("[a]\nx = 1\n[b]\ny = 1\n", "a = 3\n[b.c]\nz = 2\n"));
        assert_eq!(v["a"].as_integer(), Some(3));
        assert_eq!(v["b"]["y"].as_integer(), Some(1));
        assert_eq!(v["b"]["c"]["z"].as_integer(), Some(2));
    }

    const PRODUCT: &str = "[github]\ntemplate_repo = \"t\"\nrepo_prefix = \"ws-\"\n[llm]\nmodel = \"m\"\n[llm.openrouter]\nmonthly_usd = 10\n\
        [stack]\nbase_port = 3100\n[gopass]\nprefix = \"pfx\"\n[deploy]\ndir = \"/opt/wagudesk\"\n";

    fn root_with(product: &str, dep: Option<&str>) -> (PathBuf, Option<PathBuf>) {
        let t = std::env::temp_dir().join(format!("wgd-config-{}-{}", std::process::id(), crate::util::random_hex(4)));
        std::fs::create_dir_all(t.join("dep")).unwrap();
        std::fs::write(t.join("wagudesk.toml"), product).unwrap();
        let dep = dep.map(|d| {
            std::fs::write(t.join("dep/wagudesk.toml"), d).unwrap();
            t.join("dep")
        });
        (t, dep)
    }

    #[test]
    fn without_a_deployment_the_defaults() {
        let (root, _) = root_with(PRODUCT, None);
        let l = load(&root, None).unwrap();
        assert_eq!(l.cfg.deploy.ssh, "");
        assert_eq!(l.cfg.deploy.dir, "/opt/wagudesk");
        assert_eq!(l.cfg.github.org, "");
        assert_eq!(l.cfg.github.token_gopass, "pfx/github/token");
        assert_eq!(l.cfg.llm.api_key_gopass.as_deref(), Some("pfx/llm/api-key"));
        let o = l.cfg.llm.openrouter.as_ref().unwrap();
        assert_eq!(o.management_key_gopass, "pfx/openrouter/management-key");
        assert_eq!(o.stripe_key_gopass, "pfx/stripe");
        assert!(l.deployment.is_none());
    }

    #[test]
    fn a_deployment_overrides_explicit_paths_kept() {
        let (root, dep) = root_with(
            PRODUCT,
            Some("[github]\norg = \"acme\"\ntoken_gopass = \"me/gh\"\n[deploy]\nssh = \"srv\"\n[public]\ndomain = \"d.example\"\n"),
        );
        let l = load(&root, dep.clone()).unwrap();
        assert_eq!((l.cfg.deploy.ssh.as_str(), l.cfg.github.org.as_str(), l.cfg.public.domain.as_str()), ("srv", "acme", "d.example"));
        assert_eq!(l.cfg.github.token_gopass, "me/gh");
        assert_eq!(l.cfg.github.repo_prefix, "ws-");
        assert_eq!(l.deployment, dep);
        let shown = show(&l.text, &l.cfg).unwrap();
        assert!(shown.contains("token_gopass = \"me/gh\"") && shown.contains("management_key_gopass = \"pfx/openrouter/management-key\""), "{shown}");
    }

    #[test]
    fn the_server_ignores_a_deployment() {
        let (root, dep) = root_with(&format!("{PRODUCT}[server]\nlocal = true\n"), Some("[deploy]\nssh = \"elsewhere\"\n"));
        let l = load(&root, dep).unwrap();
        assert_eq!(l.cfg.deploy.ssh, "");
        assert!(l.deployment.is_none());
    }

    #[test]
    fn a_missing_deployment_file_is_an_error() {
        let (root, _) = root_with(PRODUCT, None);
        let e = load(&root, Some(root.join("nope"))).err().unwrap().to_string();
        assert!(e.contains("no wagudesk.toml"), "{e}");
    }

    /// The repository's own files: generic, and parse alone (no deployment).
    #[test]
    fn the_products_file_is_generic() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let l = load(&root, None).unwrap();
        assert_eq!(l.cfg.deploy.ssh, "");
        assert_eq!(l.cfg.public.domain, "");
        assert!(l.cfg.auth.superadmins.is_empty());
        assert!(l.cfg.deploy.host_caddy.is_empty() && l.cfg.backup.bucket.is_empty());
        let p = format!("{}/", l.cfg.gopass.prefix);
        assert!(l.cfg.github.token_gopass.starts_with(&p));
        assert!(l.cfg.llm.openrouter.as_ref().unwrap().management_key_gopass.starts_with(&p));
        // The example parses over it.
        let mut doc: DocumentMut = std::fs::read_to_string(root.join("wagudesk.toml")).unwrap().parse().unwrap();
        merge(&mut doc, std::fs::read_to_string(root.join("wagudesk.example.toml")).unwrap().parse().unwrap());
        let cfg: Config = toml::from_str(&doc.to_string()).unwrap();
        assert!(!cfg.deploy.ssh.is_empty() && !cfg.github.org.is_empty() && !cfg.public.domain.is_empty());
    }
}
