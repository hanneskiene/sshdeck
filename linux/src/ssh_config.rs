//! Minimal ~/.ssh/config reader: concrete `Host` aliases with HostName/User/Port.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostInfo {
    pub alias: String,
    pub host_name: Option<String>,
    pub user: Option<String>,
    pub port: Option<String>,
}

/// Where the config lives, and how relative `Include`s / `~` resolve.
#[derive(Debug, Clone)]
pub struct Paths {
    pub home: PathBuf,
    pub ssh_dir: PathBuf,
    /// `SSHDECK_CONFIG`, if set (also handed to ssh via `-F`).
    pub override_path: Option<PathBuf>,
    pub config: PathBuf,
}

impl Paths {
    pub fn from_env() -> Paths {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
        let ssh_dir = home.join(".ssh");
        let override_path = std::env::var_os("SSHDECK_CONFIG")
            .filter(|v| !v.is_empty())
            .map(|v| std::path::absolute(PathBuf::from(&v)).unwrap_or_else(|_| PathBuf::from(v)));
        let config = override_path.clone().unwrap_or_else(|| ssh_dir.join("config"));
        Paths { home, ssh_dir, override_path, config }
    }

    pub fn config_dir(&self) -> PathBuf {
        self.config.parent().map(Path::to_path_buf).unwrap_or_else(|| self.ssh_dir.clone())
    }
}

#[derive(Debug, Default)]
pub struct Loaded {
    pub hosts: Vec<HostInfo>,
    /// Every directory a config file was (or would be) read from, for change watching.
    pub dirs: BTreeSet<PathBuf>,
}

pub fn load(paths: &Paths) -> Loaded {
    let mut out = Loaded::default();
    out.dirs.insert(paths.config_dir());
    let mut seen = HashSet::new();
    let mut visited = HashSet::new();
    parse_file(paths, &paths.config, &mut out, &mut seen, &mut visited);
    out
}

#[allow(unused_assignments)] // the final flush resets state nobody reads
fn parse_file(
    paths: &Paths,
    path: &Path,
    out: &mut Loaded,
    seen: &mut HashSet<String>,
    visited: &mut HashSet<PathBuf>,
) {
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !path.is_file() || !visited.insert(canonical) {
        return;
    }
    let Ok(text) = fs::read_to_string(path) else { return };

    // Aliases of the Host block we're currently in, and the values collected for it.
    let mut current: Vec<String> = Vec::new();
    let (mut host_name, mut user, mut port): (Option<String>, Option<String>, Option<String>) =
        (None, None, None);

    macro_rules! flush {
        () => {{
            for a in current.drain(..) {
                if seen.insert(a.to_lowercase()) {
                    out.hosts.push(HostInfo {
                        alias: a,
                        host_name: host_name.clone(),
                        user: user.clone(),
                        port: port.clone(),
                    });
                }
            }
            host_name = None;
            user = None;
            port = None;
        }};
    }

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = split_keyword(line) else { continue };

        match key.to_ascii_lowercase().as_str() {
            "host" => {
                flush!();
                current = tokenize(value)
                    .into_iter()
                    .filter(|a| !a.contains(['*', '?', '!']))
                    .collect();
            }
            // Match blocks don't define selectable hosts.
            "match" => flush!(),
            "include" => {
                flush!();
                for pattern in tokenize(value) {
                    for file in expand_include(paths, &pattern, out) {
                        parse_file(paths, &file, out, seen, visited);
                    }
                }
            }
            // ssh uses the first value it sees for each keyword.
            "hostname" => host_name = host_name.or_else(|| Some(unquote(value).to_string())),
            "user" => user = user.or_else(|| Some(unquote(value).to_string())),
            "port" => port = port.or_else(|| Some(unquote(value).to_string())),
            _ => {}
        }
    }
    flush!();
}

/// `Key value`, `Key=value` or `Key = value`.
fn split_keyword(line: &str) -> Option<(&str, &str)> {
    let end = line.find(|c: char| c.is_whitespace() || c == '=')?;
    let key = &line[..end];
    let rest = line[end..].trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest).trim();
    (!key.is_empty()).then_some((key, rest))
}

fn tokenize(s: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut chars = s.char_indices().peekable();
    while let Some(&(start, c)) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        let end = if c == '"' {
            chars.next();
            match chars.find(|&(_, c)| c == '"') {
                Some((i, _)) => i + 1,
                None => s.len(),
            }
        } else {
            loop {
                match chars.peek() {
                    Some(&(i, c)) if c.is_whitespace() => break i,
                    Some(_) => {
                        chars.next();
                    }
                    None => break s.len(),
                }
            }
        };
        tokens.push(unquote(&s[start..end]).to_string());
    }
    tokens
}

fn unquote(s: &str) -> &str {
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') { &s[1..s.len() - 1] } else { s }
}

fn expand_include(paths: &Paths, pattern: &str, out: &mut Loaded) -> Vec<PathBuf> {
    let pattern = unquote(pattern);
    let mut path = match pattern.strip_prefix('~') {
        Some(rest) => PathBuf::from(format!("{}{}", paths.home.display(), rest)),
        None => PathBuf::from(pattern),
    };
    if !path.is_absolute() {
        path = paths.ssh_dir.join(path);
    }

    let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) else {
        return Vec::new();
    };
    out.dirs.insert(dir.to_path_buf());
    if !dir.is_dir() {
        return Vec::new();
    }
    if !name.contains(['*', '?']) {
        return vec![path.clone()];
    }
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_str().is_some_and(|f| wildcard(name, f)))
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    files.sort();
    files
}

/// Shell-style match supporting `*` and `?`.
fn wildcard(pattern: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    let (mut pi, mut ti) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn setup(name: &str, files: &[(&str, &str)]) -> (Tmp, Paths) {
        let root = std::env::temp_dir().join(format!("sshdeck-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let ssh = root.join(".ssh");
        for (rel, body) in files {
            let p = ssh.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, body).unwrap();
        }
        fs::create_dir_all(&ssh).unwrap();
        let paths =
            Paths { home: root.clone(), ssh_dir: ssh.clone(), override_path: None, config: ssh.join("config") };
        (Tmp(root), paths)
    }

    fn aliases(l: &Loaded) -> Vec<&str> {
        l.hosts.iter().map(|h| h.alias.as_str()).collect()
    }

    #[test]
    fn basic_fields_and_wildcards() {
        let (_t, p) = setup(
            "basic",
            &[(
                "config",
                "# comment\nHost web db \"quoted name\"\n  HostName example.com\n  User me\n  Port=2222\n  \
                 HostName ignored.com\nHost *.internal !bad\n  User x\nHost prod-*\nhost Plain\n  hostname=1.2.3.4\n",
            )],
        );
        let l = load(&p);
        assert_eq!(aliases(&l), ["web", "db", "quoted name", "Plain"]);
        let web = &l.hosts[0];
        assert_eq!(web.host_name.as_deref(), Some("example.com"));
        assert_eq!(web.user.as_deref(), Some("me"));
        assert_eq!(web.port.as_deref(), Some("2222"));
        assert_eq!(l.hosts[3].host_name.as_deref(), Some("1.2.3.4"));
        assert_eq!(l.hosts[3].user, None);
    }

    #[test]
    fn match_flushes_and_dedupes() {
        let (_t, p) = setup(
            "match",
            &[("config", "Host a\n  User one\nMatch host b\n  User two\nHost A\n  User three\nHost b\n")],
        );
        let l = load(&p);
        assert_eq!(aliases(&l), ["a", "b"]);
        assert_eq!(l.hosts[0].user.as_deref(), Some("one"));
        assert_eq!(l.hosts[1].user, None);
    }

    #[test]
    fn includes_glob_tilde_and_cycles() {
        let (_t, p) = setup(
            "include",
            &[
                ("config", "Include config.d/*.conf ~/.ssh/extra\nHost last\n"),
                ("config.d/20-b.conf", "Host b\n"),
                ("config.d/10-a.conf", "Host a\nInclude ~/.ssh/config\n"),
                ("config.d/ignored.txt", "Host nope\n"),
                ("extra", "Host extra\n  Port 22\n"),
            ],
        );
        let l = load(&p);
        assert_eq!(aliases(&l), ["a", "b", "extra", "last"]);
        assert!(l.dirs.contains(&p.ssh_dir.join("config.d")));
    }

    #[test]
    fn missing_config_is_empty() {
        let (_t, mut p) = setup("missing", &[]);
        p.config = p.ssh_dir.join("does-not-exist");
        assert!(load(&p).hosts.is_empty());
    }

    #[test]
    fn wildcard_matching() {
        assert!(wildcard("*.conf", "a.conf"));
        assert!(wildcard("a?c", "abc"));
        assert!(!wildcard("*.conf", "a.txt"));
        assert!(wildcard("*", ""));
    }
}
