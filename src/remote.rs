//! Explicit, bounded reads from public GitHub repositories and HTTPS text URLs.
use crate::error::*;
use crate::tree::{self, Tree};
use std::io::Read;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::time::Duration;
use url::Url;

const MAX_ARCHIVE: u64 = 50 * 1024 * 1024;
const MAX_UNPACKED: u64 = 400 * 1024 * 1024;

/// Tests may serve fixtures from loopback. Release builds do not contain this switch.
fn test_base() -> Option<String> {
    #[cfg(debug_assertions)]
    return std::env::var("SVM_TEST_BASE").ok();
    #[cfg(not(debug_assertions))]
    None
}

pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let o = a.octets();
            !(a.is_private()
                || a.is_loopback()
                || a.is_link_local()
                || a.is_broadcast()
                || a.is_documentation()
                || a.is_multicast()
                || o[0] == 0
                || o[0] >= 240
                || (o[0] == 100 && (o[1] & 0xc0) == 64)
                || (o[0] == 198 && (o[1] & 0xfe) == 18)
                || (o[0] == 192 && o[1] == 0 && o[2] == 0))
        }
        IpAddr::V6(a) => {
            let s = a.segments();
            if let Some(v4) = a.to_ipv4_mapped() {
                return is_public(v4.into());
            }
            // Global unicast only, without the 6to4, Teredo and documentation ranges.
            (s[0] & 0xe000) == 0x2000 && s[0] != 0x2002 && !(s[0] == 0x2001 && (s[1] == 0 || s[1] == 0xdb8))
        }
    }
}

pub fn check_url(u: &Url) -> Res<()> {
    if test_base().is_some_and(|b| u.as_str().starts_with(&b)) {
        return Ok(());
    }
    if u.scheme() != "https" {
        return Err(fail(Code::Invalid, "only https:// addresses are accepted"));
    }
    // Names are checked by the resolver. An address written as a number never needs one.
    let literal = match u.host() {
        Some(url::Host::Ipv4(a)) => Some(IpAddr::V4(a)),
        Some(url::Host::Ipv6(a)) => Some(IpAddr::V6(a)),
        _ => None,
    };
    if literal.is_some_and(|a| !is_public(a)) {
        return Err(fail(Code::Invalid, NOT_PUBLIC));
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err(fail(Code::Invalid, "the address contains credentials").hint("remove them; only public sources are supported"));
    }
    let secret = ["token", "sig", "key", "auth", "pass", "secret", "credential"];
    if u.query_pairs().any(|(k, _)| secret.iter().any(|s| k.to_lowercase().contains(s))) {
        return Err(fail(Code::Invalid, "the address contains an access token or signature").hint("use a public address without one"));
    }
    Ok(())
}

/// Address without query or fragment, safe for messages.
fn shown(u: &Url) -> String {
    let mut u = u.clone();
    u.set_query(None);
    u.set_fragment(None);
    let _ = u.set_username("");
    let _ = u.set_password(None);
    u.to_string()
}

struct Body {
    bytes: Vec<u8>,
    url: Url,
    html: bool,
}

/// One answer from a server, before redirects are followed.
struct Reply {
    status: u16,
    location: Option<String>,
    html: bool,
    body: Box<dyn Read>,
}

/// Saved answers used instead of the network, one file per address: a JSON line, then the body.
/// Everything above a single request still runs. Release builds do not contain this switch.
#[cfg(debug_assertions)]
fn saved(url: &Url) -> Option<Reply> {
    let dir = std::env::var_os("SVM_TEST_FIXTURES")?;
    let b = std::fs::read(std::path::Path::new(&dir).join(tree::sha(url.as_str().as_bytes()))).unwrap_or_else(|_| b"{\"status\":404}\n".to_vec());
    let end = b.iter().position(|c| *c == b'\n').unwrap();
    let h: serde_json::Value = serde_json::from_slice(&b[..end]).unwrap();
    Some(Reply {
        status: h["status"].as_u64().unwrap() as u16,
        location: h["location"].as_str().map(str::to_owned),
        html: h["type"].as_str().is_some_and(|t| t.contains("html")),
        body: Box::new(std::io::Cursor::new(b[end + 1..].to_vec())),
    })
}

/// Read one address without following redirects. The error says why no server answered.
fn request(agent: &ureq::Agent, url: &Url, accept: &str) -> Result<Reply, String> {
    #[cfg(debug_assertions)]
    if let Some(r) = saved(url) {
        return Ok(r);
    }
    match agent.get(url.as_str()).set("Accept", accept).call() {
        Ok(r) | Err(ureq::Error::Status(_, r)) => Ok(Reply {
            status: r.status(),
            location: r.header("Location").map(str::to_owned),
            html: r.content_type().contains("html"),
            body: Box::new(r.into_reader()),
        }),
        Err(ureq::Error::Transport(t)) if t.to_string().contains(NOT_PUBLIC) => Err(NOT_PUBLIC.into()),
        Err(ureq::Error::Transport(t)) => Err(t.message().unwrap_or("connection failed").to_owned()),
    }
}

const NOT_PUBLIC: &str = "destination is not a public address";

fn get(start: &str, accept: &str, max: u64) -> Res<Body> {
    let mut url = Url::parse(start).map_err(|_| fail(Code::Invalid, "not a valid address"))?;
    let allow_loopback = test_base().is_some();
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(10))
        .timeout(Duration::from_secs(60))
        .user_agent(concat!("svm/", env!("CARGO_PKG_VERSION")))
        // Checking inside the resolver means the address checked is the address used.
        .resolver(move |host: &str| -> std::io::Result<Vec<SocketAddr>> {
            let v: Vec<_> = host.to_socket_addrs()?.filter(|a| is_public(a.ip()) || allow_loopback && a.ip().is_loopback()).collect();
            if v.is_empty() {
                return Err(std::io::Error::other(NOT_PUBLIC));
            }
            Ok(v)
        })
        .build();
    let mut tries = 0;
    for _ in 0..12 {
        check_url(&url)?;
        match request(&agent, &url, accept) {
            Ok(r) if (300..400).contains(&r.status) => {
                let to = r.location.and_then(|l| url.join(&l).ok());
                url = to.ok_or_else(|| fail(Code::Io, format!("{} sent an invalid redirect", shown(&url))))?;
            }
            Ok(r) if r.status < 400 => {
                let mut bytes = vec![];
                r.body.take(max + 1).read_to_end(&mut bytes)?;
                if bytes.len() as u64 > max {
                    return Err(fail(Code::Invalid, format!("{} is larger than {max} bytes", shown(&url))));
                }
                return Ok(Body { bytes, url, html: r.html });
            }
            Ok(r) if r.status < 500 || tries >= 2 => {
                let hint = if r.status == 403 || r.status == 429 {
                    "the server is limiting requests; try again later"
                } else {
                    "check the address, path and ref; private sources are not supported"
                };
                return Err(fail(Code::Io, format!("{} answered with status {}", shown(&url), r.status)).hint(hint));
            }
            Err(why) if tries >= 2 || why == NOT_PUBLIC => return Err(fail(Code::Io, format!("could not read {}: {why}", shown(&url)))),
            _ => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(200 << tries));
            }
        }
    }
    Err(fail(Code::Io, "too many redirects or retries"))
}

pub struct Fetched {
    pub tree: Tree,
    pub executable: Vec<String>,
    pub commit: Option<String>,
}

pub fn text(url: &str) -> Res<(String, String)> {
    let b = get(url, "text/plain, text/markdown, */*;q=0.1", tree::MAX_FILE)?;
    if b.html {
        return Err(fail(Code::Invalid, "the address returned a web page, not a text file").hint("use the raw file address"));
    }
    let s = String::from_utf8(b.bytes).map_err(|_| fail(Code::Invalid, "the address did not return UTF-8 text"))?;
    Ok((s, shown(&b.url)))
}

pub fn parse_repo(s: &str) -> Res<(String, String)> {
    let ok = |p: &str| !p.is_empty() && p.len() <= 100 && p != "." && p != ".." && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    match s.split_once('/') {
        Some((o, r)) if ok(o) && ok(r) => Ok((o.into(), r.into())),
        _ => Err(fail(Code::Invalid, "expected github:<owner>/<repository>").hint("choose a folder with --path and a branch, tag or commit with --ref")),
    }
}

pub fn github(repo: &str, path: Option<&str>, rref: &str) -> Res<(Fetched, String)> {
    let (o, r) = parse_repo(repo)?;
    if rref.is_empty() || rref.contains("..") || !rref.bytes().all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b)) {
        return Err(fail(Code::Invalid, "invalid ref"));
    }
    if let Some(p) = path.filter(|p| !p.is_empty()) {
        tree::check_path(p)?;
    }
    let (api, dl) = match test_base() {
        Some(b) => (b.clone(), b),
        None => ("https://api.github.com".into(), "https://codeload.github.com".into()),
    };
    // Resolve first, then read that exact commit, so a moving branch cannot change what was reviewed.
    let c = get(&format!("{api}/repos/{o}/{r}/commits/{rref}"), "application/vnd.github.sha", 1000)?;
    let commit = String::from_utf8_lossy(&c.bytes).trim().to_owned();
    if commit.len() != 40 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(fail(Code::Io, "GitHub did not return a commit for that ref"));
    }
    let a = get(&format!("{dl}/{o}/{r}/tar.gz/{commit}"), "*/*", MAX_ARCHIVE)?;
    let path = match path {
        Some(p) => p.to_owned(),
        None => {
            let found = candidates(&a.bytes)?;
            match found.as_slice() {
                [] => return Err(fail(Code::Invalid, "the repository contains no SKILL.md")),
                [one] => one.clone(),
                many => {
                    let l: Vec<_> = many.iter().take(100).map(|p| format!("  {}", if p.is_empty() { "." } else { p })).collect();
                    return Err(fail(Code::Unresolved, format!("the repository contains {} skills:\n{}", many.len(), l.join("\n")))
                        .data(serde_json::json!({"candidates": many}))
                        .hint("choose one with --path <folder>"));
                }
            }
        }
    };
    let path = if path == "." { String::new() } else { path };
    let (tree, executable) = unpack(&a.bytes, &path)?;
    if tree.is_empty() {
        return Err(fail(Code::Invalid, format!("{path} does not exist at that commit")));
    }
    Ok((Fetched { tree, executable, commit: Some(commit) }, path))
}

fn entries(gz: &[u8], mut f: impl FnMut(&str, &mut tar::Entry<&mut dyn Read>) -> Res<()>) -> Res<()> {
    let mut dec = flate2::read::GzDecoder::new(gz).take(MAX_UNPACKED);
    let mut ar = tar::Archive::new(&mut dec as &mut dyn Read);
    for e in ar.entries()? {
        let mut e = e?;
        if e.header().entry_type().is_pax_global_extensions() {
            continue;
        }
        let Ok(p) = String::from_utf8(e.path_bytes().into_owned()) else { continue };
        // Archives have one top folder named after the repository.
        if let Some((_, rel)) = p.split_once('/') {
            if !rel.is_empty() {
                let rel = rel.to_owned();
                f(&rel, &mut e)?;
            }
        }
    }
    Ok(())
}

fn candidates(gz: &[u8]) -> Res<Vec<String>> {
    let mut v = vec![];
    entries(gz, |p, _| {
        if p == "SKILL.md" {
            v.push(String::new());
        } else if let Some(d) = p.strip_suffix("/SKILL.md") {
            if tree::check_path(d).is_ok() {
                v.push(d.to_owned());
            }
        }
        Ok(())
    })?;
    v.sort();
    Ok(v)
}

fn unpack(gz: &[u8], path: &str) -> Res<(Tree, Vec<String>)> {
    let prefix = if path.is_empty() { String::new() } else { format!("{path}/") };
    let (mut t, mut x) = (Tree::new(), vec![]);
    entries(gz, |p, e| {
        let Some(rel) = p.strip_prefix(&prefix) else { return Ok(()) };
        let kind = e.header().entry_type();
        if kind.is_dir() || rel.is_empty() {
            return Ok(());
        }
        if !kind.is_file() {
            return Err(fail(Code::Invalid, format!("{} is a link or special file", tree::clean(rel))));
        }
        tree::check_path(rel)?;
        if e.size() > tree::MAX_FILE || t.len() >= tree::MAX_FILES {
            return Err(fail(Code::Invalid, format!("{rel}: the package is too large")));
        }
        let mut b = vec![];
        e.read_to_end(&mut b)?;
        if e.header().mode().unwrap_or(0) & 0o111 != 0 {
            x.push(rel.to_owned());
        }
        if t.insert(rel.to_owned(), b).is_some() {
            return Err(fail(Code::Invalid, format!("{rel} appears twice")));
        }
        Ok(())
    })?;
    tree::check_tree(&t)?;
    Ok((t, x))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_addresses() {
        for a in [
            "127.0.0.1",
            "10.1.1.1",
            "169.254.169.254",
            "192.168.0.1",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fe80::1",
            "fd00::1",
            "::ffff:127.0.0.1",
            "64:ff9b::7f00:1",
            "2002:7f00:1::",
        ] {
            assert!(!is_public(a.parse().unwrap()), "{a}");
        }
        for a in ["140.82.112.3", "2606:50c0:8000::153"] {
            assert!(is_public(a.parse().unwrap()), "{a}");
        }
    }

    #[test]
    fn unsafe_urls() {
        for u in [
            "http://example.org/a",
            "file:///etc/passwd",
            "https://u:p@example.org/a",
            "https://example.org/a?access_token=x",
            "https://example.org/?X-Amz-Signature=1",
        ] {
            assert!(check_url(&Url::parse(u).unwrap()).is_err(), "{u}");
        }
        assert!(check_url(&Url::parse("https://example.org/a.md?v=2").unwrap()).is_ok());
    }

    #[test]
    fn private_hosts_are_refused() {
        // A name is refused by the resolver, a number before that.
        assert!(get("https://localhost:1/x", "*/*", 10).err().unwrap().msg.contains("not a public address"));
        let e = get("https://127.0.0.1:1/x", "*/*", 10).err().unwrap();
        assert!(e.msg.contains("not a public address"), "{}", e.msg);
    }
}
