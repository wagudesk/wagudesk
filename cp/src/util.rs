//! Processes, gopass, files. Secrets go to children through the environment
//! or stdin, never through argv, and are never printed.

use anyhow::{bail, Context, Result};
use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

pub struct Cmd {
    inner: Command,
    stdin: Option<String>,
    quiet_stderr: bool,
    null_stdin: bool,
}

impl Cmd {
    pub fn new(program: &str) -> Self {
        Cmd { inner: Command::new(program), stdin: None, quiet_stderr: false, null_stdin: false }
    }
    pub fn arg(mut self, a: impl AsRef<OsStr>) -> Self {
        self.inner.arg(a);
        self
    }
    pub fn args<I, S>(mut self, a: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.inner.args(a);
        self
    }
    pub fn env(mut self, k: &str, v: impl AsRef<OsStr>) -> Self {
        self.inner.env(k, v);
        self
    }
    pub fn cwd(mut self, d: &Path) -> Self {
        self.inner.current_dir(d);
        self
    }
    pub fn stdin(mut self, s: &str) -> Self {
        self.stdin = Some(s.to_string());
        self
    }
    /// stdin from /dev/null instead of inherited (gopass reads: `gopass cat`
    /// with a non-terminal stdin WRITES it into the secret).
    pub fn null_stdin(mut self) -> Self {
        self.null_stdin = true;
        self
    }
    pub fn quiet_stderr(mut self) -> Self {
        self.quiet_stderr = true;
        self
    }
    /// git over HTTPS with the GitHub token from the environment (a credential
    /// helper that reads $WGD_GH_TOKEN: the token is never in argv).
    pub fn gh_auth(self, gh: &crate::gh::Github) -> Self {
        self.env("WGD_GH_TOKEN", gh.token())
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_CONFIG_COUNT", "2")
            .env("GIT_CONFIG_KEY_0", "credential.helper")
            .env("GIT_CONFIG_VALUE_0", "")
            .env("GIT_CONFIG_KEY_1", "credential.helper")
            .env(
                "GIT_CONFIG_VALUE_1",
                "!f() { test \"$1\" = get && echo username=x-access-token && echo \"password=$WGD_GH_TOKEN\"; }; f",
            )
    }
    fn describe(&self) -> String {
        let p = self.inner.get_program().to_string_lossy();
        let a: Vec<_> = self.inner.get_args().take(3).map(|a| a.to_string_lossy().into_owned()).collect();
        format!("{p} {}", a.join(" "))
    }
    fn spawn(mut self, capture: bool) -> Result<(std::process::ExitStatus, String)> {
        let what = self.describe();
        self.inner.stdin(if self.stdin.is_some() {
            Stdio::piped()
        } else if self.null_stdin {
            Stdio::null()
        } else {
            Stdio::inherit()
        });
        self.inner.stdout(if capture { Stdio::piped() } else { Stdio::inherit() });
        if self.quiet_stderr {
            self.inner.stderr(Stdio::null());
        }
        let mut child = self.inner.spawn().with_context(|| format!("spawn {what}"))?;
        if let Some(s) = self.stdin.take() {
            child.stdin.take().unwrap().write_all(s.as_bytes())?;
        }
        let out = child.wait_with_output()?;
        if !out.status.success() {
            bail!("{what}: exit {}", out.status);
        }
        Ok((out.status, String::from_utf8_lossy(&out.stdout).into_owned()))
    }
}

pub fn run(c: Cmd) -> Result<()> {
    c.spawn(false).map(|_| ())
}

pub fn run_out(c: Cmd) -> Result<String> {
    c.spawn(true).map(|(_, o)| o)
}

/// A whole secret, every line (`gopass cat`): for multi-line values such as
/// an age key or `stack-env` (`gopass show -o` only gives the first line).
pub fn gopass_get_full(path: &str) -> Result<String> {
    run_out(Cmd::new("gopass").args(["cat", path]).null_stdin().quiet_stderr()).with_context(|| format!("gopass cat {path}"))
}

/// The first line of a secret (`gopass show -o`): single-line values only.
pub fn gopass_get(path: &str) -> Result<String> {
    let s = run_out(Cmd::new("gopass").args(["show", "-o", path]).null_stdin().quiet_stderr())
        .with_context(|| format!("gopass show {path}"))?;
    Ok(s.trim_end_matches('\n').to_string())
}

/// Store a secret (stdin, not argv). Overwrites.
pub fn gopass_put(path: &str, value: &str) -> Result<()> {
    run(Cmd::new("gopass").args(["insert", "-f", path]).stdin(value).quiet_stderr())
        .with_context(|| format!("gopass insert {path}"))
}

pub fn random_hex(bytes: usize) -> String {
    use rand::RngCore;
    let mut b = vec![0u8; bytes];
    rand::rngs::OsRng.fill_bytes(&mut b);
    hex::encode(b)
}

/// A random password from a URL-safe alphabet (no ambiguous quoting).
pub fn random_password(len: usize) -> String {
    use rand::Rng;
    const A: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789-_";
    let mut r = rand::rngs::OsRng;
    (0..len).map(|_| A[r.gen_range(0..A.len())] as char).collect()
}

pub fn write_private(path: &Path, content: &str) -> Result<()> {
    let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
        .with_context(|| format!("create {}", path.display()))?;
    f.write_all(content.as_bytes())?;
    Ok(())
}

/// Write a 0600 file, replacing it atomically if it exists.
pub fn write_private_replace(path: &Path, content: &str) -> Result<()> {
    let tmp = path.with_extension("tmp");
    let _ = fs::remove_file(&tmp);
    write_private(&tmp, content)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Replace `{{WGD_*}}` placeholders in every UTF-8 file of a tree (not .git).
pub fn render_tree(dir: &Path, vars: &[(&str, &str)]) -> Result<()> {
    for e in fs::read_dir(dir)? {
        let p = e?.path();
        if p.file_name() == Some(OsStr::new(".git")) {
            continue;
        }
        if p.is_dir() {
            render_tree(&p, vars)?;
        } else if let Ok(s) = fs::read_to_string(&p) {
            if s.contains("{{WGD_") {
                let mut out = s;
                for (k, v) in vars {
                    out = out.replace(k, v);
                }
                fs::write(&p, out)?;
            }
        }
    }
    Ok(())
}

/// Numbered phases of a command, each one's time printed when it ends, and
/// a summary at the end.
pub struct Phases {
    total: usize,
    n: usize,
    t0: std::time::Instant,
    cur: Option<(String, std::time::Instant)>,
    done: Vec<(String, f64)>,
}

impl Phases {
    pub fn new(total: usize) -> Self {
        Phases { total, n: 0, t0: std::time::Instant::now(), cur: None, done: Vec::new() }
    }
    fn close(&mut self) {
        if let Some((name, t)) = self.cur.take() {
            let s = t.elapsed().as_secs_f64();
            println!("  ({s:.1} s)");
            self.done.push((name, s));
        }
    }
    /// `key`: its name in the summary.
    pub fn next(&mut self, key: &str, title: &str) {
        self.close();
        self.n += 1;
        println!("[{}/{}] {title}", self.n, self.total);
        self.cur = Some((key.to_string(), std::time::Instant::now()));
    }
    pub fn finish(mut self) {
        self.close();
        let parts: Vec<String> = self.done.iter().map(|(n, s)| format!("{n} {s:.1}s")).collect();
        println!("timings: {} | total {:.1}s", parts.join(", "), self.t0.elapsed().as_secs_f64());
    }
}
