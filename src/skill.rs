//! Agent Skills format: frontmatter parsing, validation and text normalization.
use crate::error::*;
use crate::tree::*;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize, Debug, Clone)]
pub struct Meta {
    pub name: String,
    pub description: String,
    pub license: Option<String>,
    pub compatibility: Option<String>,
    #[serde(default)]
    pub metadata: BTreeMap<String, serde_yaml_ng::Value>,
    #[serde(rename = "allowed-tools")]
    pub allowed_tools: Option<serde_yaml_ng::Value>,
    pub hooks: Option<serde_yaml_ng::Value>,
}

impl Meta {
    pub fn version(&self) -> Option<String> {
        match self.metadata.get("version")? {
            serde_yaml_ng::Value::String(s) => Some(s.clone()),
            serde_yaml_ng::Value::Number(n) => Some(n.to_string()),
            _ => None,
        }
    }
    pub fn author(&self) -> Option<String> {
        self.metadata.get("author")?.as_str().map(str::to_owned)
    }
}

pub fn valid_name(n: &str) -> bool {
    (1..=64).contains(&n.len())
        && n.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !n.starts_with('-')
        && !n.ends_with('-')
        && !n.contains("--")
}

pub fn check_name(n: &str) -> Res<()> {
    if valid_name(n) {
        return Ok(());
    }
    Err(fail(Code::Invalid, format!("invalid skill name \"{}\"", clean(n)))
        .hint("use 1-64 lowercase letters, digits and single hyphens, for example release-checklist"))
}

pub fn valid_label(v: &str) -> bool {
    (1..=64).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
}

/// Byte range of the YAML between the two `---` lines, if any.
fn yaml_range(text: &str) -> Option<(usize, usize)> {
    let first = text.split_inclusive('\n').next()?;
    if first.trim_end() != "---" {
        return None;
    }
    let mut pos = first.len();
    for line in text[pos..].split_inclusive('\n') {
        if line.trim_end() == "---" {
            return Some((first.len(), pos));
        }
        pos += line.len();
    }
    None
}

pub fn has_frontmatter(text: &str) -> bool {
    yaml_range(text).is_some()
}

pub fn parse(text: &str) -> Res<Meta> {
    let (a, b) = yaml_range(text)
        .ok_or_else(|| fail(Code::Invalid, "SKILL.md has no frontmatter").hint("it must start with a --- block containing name and description"))?;
    let m: Meta = serde_yaml_ng::from_str(&text[a..b]).map_err(|e| fail(Code::Invalid, format!("SKILL.md metadata: {}", clean(&e.to_string()))))?;
    check_name(&m.name)?;
    let n = m.description.chars().count();
    if m.description.trim().is_empty() || n > 1024 {
        return Err(fail(Code::Invalid, "description must contain 1-1024 characters"));
    }
    if m.compatibility.as_ref().is_some_and(|c| c.is_empty() || c.chars().count() > 500) {
        return Err(fail(Code::Invalid, "compatibility must contain 1-500 characters"));
    }
    Ok(m)
}

/// Change one top-level scalar line and confirm the result parses as intended.
pub fn set_name(text: &str, name: &str) -> Res<String> {
    if parse(text)?.name == name {
        return Ok(text.to_owned());
    }
    let (a, b) = yaml_range(text).unwrap();
    let mut out = text[..a].to_owned();
    for line in text[a..b].split_inclusive('\n') {
        if line.starts_with("name:") {
            out.push_str(&format!("name: {name}{}", if line.ends_with("\r\n") { "\r\n" } else { "\n" }));
        } else {
            out.push_str(line);
        }
    }
    out.push_str(&text[b..]);
    if parse(&out)?.name != name {
        return Err(fail(Code::Unsupported, "cannot rename this skill: its name is not on a single line"));
    }
    Ok(out)
}

/// Claude Code runs `!`-prefixed inline code and code blocks opened with "```!" before the model sees the text.
pub fn runs_on_load(text: &str) -> bool {
    let inline = text.match_indices("!`").any(|(i, _)| {
        let starts = text[..i].chars().next_back().is_none_or(char::is_whitespace);
        starts && text[i + 2..].find('`').is_some_and(|n| n > 0)
    });
    inline || text.lines().any(|l| l.trim_start().starts_with("```!"))
}

/// Remove tool requests and hooks together with any indented continuation lines.
fn drop_requests(text: &str) -> String {
    let Some((a, b)) = yaml_range(text) else { return text.to_owned() };
    let mut out = text[..a].to_owned();
    let mut dropping = false;
    for line in text[a..b].split_inclusive('\n') {
        if line.starts_with("allowed-tools:") || line.starts_with("hooks:") {
            dropping = true;
        } else if !line.starts_with([' ', '\t', '-']) {
            dropping = false;
        }
        if !dropping {
            out.push_str(line);
        }
    }
    out.push_str(&text[b..]);
    out
}

/// Turn a plain note into a skill. The note's text is kept byte for byte after the header.
pub fn from_note(name: &str, description: &str, body: &str) -> Res<Tree> {
    check_name(name)?;
    let d = serde_json::to_string(description.trim())?;
    let text = format!("---\nname: {name}\ndescription: {d}\n---\n{body}");
    parse(&text)?;
    Ok(Tree::from([("SKILL.md".to_owned(), text.into_bytes())]))
}

pub fn name_from_file(stem: &str) -> String {
    let s: String = stem.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-").chars().take(64).collect()
}

pub struct Report {
    pub meta: Meta,
    /// Reasons this package cannot be activated intact.
    pub unsupported: Vec<String>,
    pub warnings: Vec<String>,
}

fn supported_file(p: &str) -> bool {
    let file = p.rsplit('/').next().unwrap();
    if p.starts_with("scripts/") || p.starts_with("agents/") || p.split('/').any(|c| c.starts_with('.')) {
        return false;
    }
    match file.rsplit_once('.') {
        Some((_, ext)) => ["md", "markdown", "txt", "json", "yaml", "yml", "toml", "csv", "tsv"].contains(&ext.to_lowercase().as_str()),
        None => ["LICENSE", "LICENCE", "NOTICE", "README", "CHANGELOG", "AUTHORS"].contains(&file.to_uppercase().as_str()),
    }
}

fn file_problem(p: &str, b: &[u8]) -> Option<String> {
    if !supported_file(p) {
        return Some(format!("{p}: executable, agent configuration or unsupported file type"));
    }
    if b.starts_with(b"#!") {
        return Some(format!("{p}: starts with an interpreter line"));
    }
    if std::str::from_utf8(b).is_err() || b.contains(&0) {
        return Some(format!("{p}: not UTF-8 text"));
    }
    None
}

pub fn validate(t: &Tree, executable: &[String]) -> Res<Report> {
    check_tree(t)?;
    let main = t.get("SKILL.md").ok_or_else(|| fail(Code::Invalid, "package has no SKILL.md at its root"))?;
    let text = std::str::from_utf8(main).map_err(|_| fail(Code::Invalid, "SKILL.md is not UTF-8 text"))?;
    let meta = parse(text)?;
    let mut unsupported: Vec<String> = t.iter().filter_map(|(p, b)| file_problem(p, b)).collect();
    for p in executable {
        if !unsupported.iter().any(|u| u.starts_with(&format!("{p}:"))) {
            unsupported.push(format!("{p}: has the executable permission"));
        }
    }
    if meta.allowed_tools.is_some() {
        unsupported.push("SKILL.md: requests tool permissions (allowed-tools)".into());
    }
    if meta.hooks.is_some() {
        unsupported.push("SKILL.md: declares commands to run automatically (hooks)".into());
    }
    let mut warnings = vec![];
    if runs_on_load(text) {
        warnings.push("SKILL.md contains a command that Claude Code would run while loading it; it cannot be applied for Claude".into());
    }
    for (p, b) in t {
        let s = String::from_utf8_lossy(b);
        if s.chars().any(is_hidden) {
            warnings.push(format!("{p} contains invisible or direction-changing characters"));
        }
        if s.contains("http://") || s.contains("https://") {
            warnings.push(format!("{p} contains external links"));
        }
        for part in s.split("](").skip(1) {
            let link = part.split([')', '#', ' ']).next().unwrap_or("");
            if p == "SKILL.md" && !link.is_empty() && !link.contains(':') && !link.starts_with('/') {
                let l = link.trim_start_matches("./");
                if !t.contains_key(l) {
                    warnings.push(format!("SKILL.md refers to a missing file: {}", clean(l)));
                }
            }
        }
    }
    Ok(Report { meta, unsupported, warnings })
}

/// Keep only reviewed text. Returns the derivative and what was left out.
pub fn instructions_only(t: &Tree, executable: &[String]) -> (Tree, Vec<String>) {
    let mut out = Tree::new();
    let mut omitted = vec![];
    for (p, b) in t {
        // SKILL.md is always instruction text, whatever its permission bits say.
        if p != "SKILL.md" && (file_problem(p, b).is_some() || executable.contains(p)) {
            omitted.push(p.clone());
        } else {
            out.insert(p.clone(), b.clone());
        }
    }
    if let Some(text) = out.get("SKILL.md").and_then(|b| String::from_utf8(b.clone()).ok()) {
        let n = drop_requests(&text);
        if n != text {
            omitted.push("SKILL.md: tool requests or hooks".into());
            out.insert("SKILL.md".into(), n.into_bytes());
        }
    }
    (out, omitted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for ok in ["a", "release-checklist", "v2"] {
            assert!(valid_name(ok));
        }
        for bad in ["", "-a", "a-", "a--b", "A", "a/b", "..", "a b"] {
            assert!(!valid_name(bad), "{bad}");
        }
        assert_eq!(name_from_file("Release  Checklist_v2"), "release-checklist-v2");
    }

    #[test]
    fn note_keeps_body_and_escapes_description() {
        let t = from_note("n", "say \"hi\": yes", "a\r\nb").unwrap();
        let s = String::from_utf8(t["SKILL.md"].clone()).unwrap();
        assert!(s.ends_with("---\na\r\nb"));
        assert_eq!(parse(&s).unwrap().description, "say \"hi\": yes");
    }

    #[test]
    fn rename_touches_only_the_name_line() {
        let s = "---\nname: old\ndescription: d\n---\nname: old\n";
        assert_eq!(set_name(s, "new").unwrap(), "---\nname: new\ndescription: d\n---\nname: old\n");
    }

    #[test]
    fn tool_request_is_removed_with_its_list() {
        let s = "---\nname: a\nallowed-tools:\n  - Bash\nhooks:\n  Stop:\n    - x\ndescription: d\n---\nx";
        assert_eq!(drop_requests(s), "---\nname: a\ndescription: d\n---\nx");
    }

    #[test]
    fn load_time_commands() {
        for y in ["!`date`", "now !`date` ok", "a\n```!\ndate\n```", "x\n  ```! sh\n"] {
            assert!(runs_on_load(y), "{y}");
        }
        for n in ["wow!", "use `!` here", "not!`date`", "```\n!date\n```", "!``"] {
            assert!(!runs_on_load(n), "{n}");
        }
    }

    #[test]
    fn merge_and_conflict() {
        let t = |s: &str| Tree::from([("SKILL.md".to_owned(), s.as_bytes().to_vec())]);
        let base = t("a\nb\nc\nd\ne\nf\ng\n");
        let (m, c) = merge(&base, &t("A\nb\nc\nd\ne\nf\ng\n"), &t("a\nb\nc\nd\ne\nf\nG\n"));
        assert!(c.is_empty());
        assert_eq!(m, t("A\nb\nc\nd\ne\nf\nG\n"));
        let (m, c) = merge(&base, &t("A\nb\nc\nd\ne\nf\ng\n"), &t("Z\nb\nc\nd\ne\nf\ng\n"));
        assert_eq!(c, ["SKILL.md"]);
        assert!(has_markers(&m).is_some());
    }

    #[test]
    fn unsafe_paths() {
        for p in ["../x", "/x", "a/../b", "a\\b", "a//b", "a/", "é", "a\nb"] {
            assert!(check_path(p).is_err(), "{p}");
        }
        assert!(check_path("references/a b.md").is_ok());
    }
}
