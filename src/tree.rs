//! A skill's files, held in memory so the bytes reviewed are the bytes stored.
use crate::error::*;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path};

pub type Tree = BTreeMap<String, Vec<u8>>;

pub const MAX_FILES: usize = 200;
pub const MAX_FILE: u64 = 1024 * 1024;
pub const MAX_TOTAL: u64 = 5 * 1024 * 1024;
const MAX_DEPTH: usize = 8;

pub fn sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Digest of the inventory: path, length and content hash of every file, in path order.
pub fn digest(t: &Tree) -> String {
    let mut s = String::from("svm-tree-1\n");
    for (p, b) in t {
        s.push_str(&format!("{p}\0{}\0{}\n", b.len(), sha(b)));
    }
    sha(s.as_bytes())
}

pub fn is_digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn short(d: &str) -> &str {
    d.get(..12).unwrap_or(d)
}

/// Accept only plain relative ASCII paths, so nothing can escape a skill folder.
pub fn check_path(p: &str) -> Res<()> {
    let ok = !p.is_empty()
        && p.len() <= 200
        && p.bytes().all(|b| (0x20..0x7f).contains(&b) && b != b'\\')
        && Path::new(p).components().all(|c| matches!(c, Component::Normal(_)))
        && !p.contains("//")
        && !p.ends_with('/');
    if !ok {
        return Err(fail(Code::Invalid, format!("unsafe path in package: {}", clean(p))));
    }
    if p.split('/').count() > MAX_DEPTH {
        return Err(fail(Code::Invalid, format!("path is nested too deeply: {p}")));
    }
    Ok(())
}

pub fn check_tree(t: &Tree) -> Res<()> {
    if t.len() > MAX_FILES {
        return Err(fail(Code::Invalid, format!("package has more than {MAX_FILES} files")));
    }
    let mut seen = BTreeSet::new();
    let mut total = 0;
    for (p, b) in t {
        check_path(p)?;
        if b.len() as u64 > MAX_FILE {
            return Err(fail(Code::Invalid, format!("{p} is larger than {MAX_FILE} bytes")));
        }
        total += b.len() as u64;
        if !seen.insert(p.to_lowercase()) {
            return Err(fail(Code::Invalid, format!("paths differ only by letter case: {p}")));
        }
    }
    if total > MAX_TOTAL {
        return Err(fail(Code::Invalid, format!("package is larger than {MAX_TOTAL} bytes")));
    }
    Ok(())
}

pub fn read_bounded(p: &Path) -> Res<Vec<u8>> {
    let meta = fs::symlink_metadata(p).map_err(|e| fail(Code::Io, format!("{}: {e}", p.display())))?;
    if !meta.is_file() {
        return Err(fail(Code::Invalid, format!("{} is not a regular file", p.display())));
    }
    let mut v = Vec::new();
    fs::File::open(p)?.take(MAX_FILE + 1).read_to_end(&mut v)?;
    if v.len() as u64 > MAX_FILE {
        return Err(fail(Code::Invalid, format!("{} is larger than {MAX_FILE} bytes", p.display())));
    }
    Ok(v)
}

#[derive(Default, Debug)]
pub struct Read1 {
    pub tree: Tree,
    pub skipped: Vec<String>,
    pub executable: Vec<String>,
}

/// Read a folder without following links. Links and special files are errors.
pub fn read_dir(root: &Path) -> Res<Read1> {
    let mut out = Read1::default();
    walk(root, "", &mut out)?;
    check_tree(&out.tree)?;
    Ok(out)
}

fn walk(dir: &Path, prefix: &str, out: &mut Read1) -> Res<()> {
    let mut entries: Vec<_> = fs::read_dir(dir).map_err(|e| fail(Code::Io, format!("{}: {e}", dir.display())))?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().into_string().map_err(|_| fail(Code::Invalid, format!("non UTF-8 filename in {}", dir.display())))?;
        let rel = format!("{prefix}{name}");
        if name == ".git" || name == ".DS_Store" {
            out.skipped.push(rel);
            continue;
        }
        check_path(&rel)?;
        let meta = fs::symlink_metadata(e.path())?;
        if meta.is_symlink() {
            return Err(fail(Code::Invalid, format!("{rel} is a symbolic link; links are not accepted")));
        } else if meta.is_dir() {
            walk(&e.path(), &format!("{rel}/"), out)?;
        } else if meta.is_file() {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o111 != 0 {
                out.executable.push(rel.clone());
            }
            out.tree.insert(rel, read_bounded(&e.path())?);
            if out.tree.len() > MAX_FILES {
                return Err(fail(Code::Invalid, format!("package has more than {MAX_FILES} files")));
            }
        } else {
            return Err(fail(Code::Invalid, format!("{rel} is a special file")));
        }
    }
    Ok(())
}

pub fn write_dir(root: &Path, t: &Tree) -> Res<()> {
    check_tree(t)?;
    fs::create_dir_all(root)?;
    for (p, b) in t {
        let f = root.join(p);
        crate::fault::space()?;
        fs::create_dir_all(f.parent().unwrap())?;
        let mut h = fs::OpenOptions::new().write(true).create_new(true).open(&f)?;
        h.write_all(b)?;
        h.sync_all()?;
    }
    Ok(())
}

/// Replace a file so readers see either the old or the new content.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Res<()> {
    let dir = path.parent().unwrap();
    let tmp = dir.join(format!(".svm-{}.tmp", uuid::Uuid::new_v4().simple()));
    let r = (|| {
        crate::fault::space()?;
        let mut h = fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        h.write_all(bytes)?;
        h.sync_all()?;
        fs::rename(&tmp, path)?;
        fs::File::open(dir)?.sync_all()
    })();
    if r.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    Ok(r?)
}

/// Make untrusted text safe to print: control and direction-changing characters become visible.
pub fn clean(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\n' | '\t' => c.to_string(),
            c if c.is_control() || is_hidden(c) => format!("\\u{{{:x}}}", c as u32),
            c => c.to_string(),
        })
        .collect()
}

pub fn is_hidden(c: char) -> bool {
    matches!(c as u32, 0x200b..=0x200f | 0x202a..=0x202e | 0x2060..=0x2069 | 0xfeff | 0xe0000..=0xe007f)
}

pub fn diff(a: &Tree, b: &Tree) -> String {
    let mut out = String::new();
    let paths: BTreeSet<_> = a.keys().chain(b.keys()).collect();
    for p in paths {
        let (x, y) = (a.get(p), b.get(p));
        if x == y {
            continue;
        }
        let state = match (x, y) {
            (None, _) => "added",
            (_, None) => "removed",
            _ => "changed",
        };
        out.push_str(&format!("### {p} ({state})\n"));
        let s = |v: Option<&Vec<u8>>| String::from_utf8_lossy(v.map_or(&[][..], |v| v)).into_owned();
        let (x, y) = (s(x), s(y));
        out.push_str(&clean(&diffy::create_patch(&x, &y).to_string()));
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

pub fn inventory(t: &Tree) -> Vec<serde_json::Value> {
    t.iter().map(|(p, b)| serde_json::json!({"path": p, "bytes": b.len(), "sha256": sha(b)})).collect()
}

/// Three-way merge of whole packages. Returns the merged tree and the conflicting paths.
pub fn merge(base: &Tree, ours: &Tree, theirs: &Tree) -> (Tree, Vec<String>) {
    let mut out = Tree::new();
    let mut conflicts = vec![];
    let paths: BTreeSet<_> = base.keys().chain(ours.keys()).chain(theirs.keys()).collect();
    for p in paths {
        let (b, o, t) = (base.get(p), ours.get(p), theirs.get(p));
        let pick = if o == b {
            t.cloned()
        } else if t == b || o == t {
            o.cloned()
        } else {
            let s = |v: Option<&Vec<u8>>| String::from_utf8_lossy(v.map_or(&[][..], |v| v)).into_owned();
            let (bs, os, ts) = (s(b), s(o), s(t));
            let merged =
                if o.is_none() || t.is_none() { Err(format!("<<<<<<< local\n{os}\n=======\n{ts}\n>>>>>>> incoming\n")) } else { diffy::merge(&bs, &os, &ts) };
            Some(match merged {
                Ok(m) => m.into_bytes(),
                Err(m) => {
                    conflicts.push(p.clone());
                    m.into_bytes()
                }
            })
        };
        if let Some(v) = pick {
            out.insert(p.clone(), v);
        }
    }
    (out, conflicts)
}

pub fn has_markers(t: &Tree) -> Option<String> {
    t.iter().find(|(_, b)| String::from_utf8_lossy(b).lines().any(|l| l.starts_with("<<<<<<< ") || l.starts_with(">>>>>>> "))).map(|(p, _)| p.clone())
}
