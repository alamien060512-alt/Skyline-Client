//! Pack files, `shaders.properties`, language files and user-tweakable options.

use anyhow::{Context, Result, ensure};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Read;
use std::path::Path;

/// All text files below `shaders/`, keyed by path relative to it.
#[derive(Default)]
pub struct Files(pub HashMap<String, String>);

const MAX_FILE: u64 = 4 << 20;
const MAX_FILES: usize = 4000;

fn is_text(n: &str) -> bool {
    ["fsh", "vsh", "gsh", "csh", "glsl", "inc", "settings", "properties", "lang", "h", "frag", "vert", "txt"].iter().any(|e| n.ends_with(&format!(".{e}")))
}

impl Files {
    pub fn open(path: &Path) -> Result<Self> {
        let mut out = HashMap::new();
        if path.is_dir() {
            let root = if path.join("shaders").is_dir() { path.join("shaders") } else { path.to_path_buf() };
            let mut stack = vec![root.clone()];
            while let Some(d) = stack.pop() {
                for e in std::fs::read_dir(d)?.flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        stack.push(p);
                    } else if is_text(&p.to_string_lossy()) && out.len() < MAX_FILES {
                        let rel = p.strip_prefix(&root)?.to_string_lossy().replace('\\', "/");
                        out.insert(rel, String::from_utf8_lossy(&std::fs::read(&p)?).into_owned());
                    }
                }
            }
        } else {
            let mut z = zip::ZipArchive::new(std::io::BufReader::new(std::fs::File::open(path)?)).context("not a zip archive")?;
            for i in 0..z.len() {
                let e = z.by_index(i)?;
                let name = e.name()?.replace('\\', "/");
                // Some archives wrap everything in one folder.
                let Some(at) = name.find("shaders/").filter(|i| *i == 0 || name.as_bytes()[i - 1] == b'/') else { continue };
                if e.is_dir() || !is_text(&name) || out.len() >= MAX_FILES {
                    continue;
                }
                let rel = name[at + 8..].to_string();
                let mut b = Vec::new();
                e.take(MAX_FILE).read_to_end(&mut b)?;
                out.insert(rel, String::from_utf8_lossy(&b).into_owned());
            }
        }
        ensure!(out.keys().any(|k| k.ends_with(".fsh")), "no shaders/*.fsh programs were found");
        Ok(Self(out))
    }
}

/// `key=value` lines with `#` comments and `\` continuations.
pub fn properties(text: &str) -> BTreeMap<String, String> {
    text.replace("\r\n", "\n")
        .replace("\\\n", " ")
        .lines()
        .filter(|l| !l.trim_start().starts_with(['#', '!']))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShaderOption {
    pub name: String,
    pub default: String,
    /// `true`/`false` for toggles, otherwise the allowed values.
    pub values: Vec<String>,
    pub comment: String,
}
impl ShaderOption {
    pub fn is_toggle(&self) -> bool {
        self.values == ["true", "false"]
    }
}

struct Line<'a> {
    name: &'a str,
    default: String,
    values: Vec<String>,
    comment: &'a str,
}

fn is_name(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !s.starts_with(|c: char| c.is_ascii_digit())
}

/// Recognises OptiFine option lines: `#define X`, `//#define X`, `#define X 1 // [1 2]` and
/// `const int X = 1; // [1 2]`.
fn option_line(line: &str) -> Option<Line<'_>> {
    let t = line.trim();
    let (off, body) = match t.strip_prefix("//") {
        Some(r) => (true, r.trim_start()),
        None => (false, t),
    };
    let (code, comment) = body.split_once("//").unwrap_or((body, ""));
    let list = comment.split_once('[').and_then(|(_, r)| r.split_once(']')).map(|(v, _)| v.split_whitespace().map(str::to_string).collect::<Vec<_>>());
    let comment = comment.rsplit(']').next().unwrap_or("").trim();
    if let Some(d) = code.strip_prefix("#define") {
        let mut it = d.split_whitespace();
        let name = it.next().filter(|n| is_name(n))?;
        return match (it.next(), list) {
            (None, _) => Some(Line { name, default: (!off).to_string(), values: vec!["true".into(), "false".into()], comment }),
            (Some(v), Some(values)) if !off && it.next().is_none() => Some(Line { name, default: v.into(), values, comment }),
            _ => None,
        };
    }
    if !off && let Some(d) = code.strip_prefix("const ") {
        let (left, v) = d.split_once('=')?;
        let name = left.split_whitespace().nth(1).filter(|n| is_name(n))?;
        return Some(Line { name, default: v.trim().trim_end_matches(';').trim().into(), values: list?, comment });
    }
    None
}

/// Every option in the pack. Toggles count only if some file tests them with `#ifdef`.
pub fn collect(files: &Files) -> Vec<ShaderOption> {
    let mut tested = BTreeSet::new();
    for text in files.0.values() {
        for l in text.lines().map(str::trim_start) {
            if let Some(r) = l.strip_prefix("#ifdef").or(l.strip_prefix("#ifndef")) {
                tested.insert(r.split_whitespace().next().unwrap_or_default().to_string());
            } else if l.starts_with("#if") || l.starts_with("#elif") {
                for part in l.split("defined").skip(1) {
                    tested.insert(part.trim_start_matches([' ', '(']).split(|c: char| !(c.is_alphanumeric() || c == '_')).next().unwrap_or_default().to_string());
                }
            }
        }
    }
    let mut out: BTreeMap<String, ShaderOption> = BTreeMap::new();
    let mut names: Vec<_> = files.0.keys().filter(|k| !k.ends_with(".properties") && !k.ends_with(".lang")).collect();
    names.sort();
    for n in names {
        for o in files.0[n].lines().filter_map(option_line) {
            let toggle = o.values == ["true", "false"];
            if (toggle && !tested.contains(o.name)) || out.contains_key(o.name) {
                continue;
            }
            let mut values = o.values;
            if !values.contains(&o.default) {
                values.insert(0, o.default.clone());
            }
            out.insert(o.name.into(), ShaderOption { name: o.name.into(), default: o.default, values, comment: o.comment.into() });
        }
    }
    out.into_values().collect()
}

/// Rewrites option lines in one file according to the user's choices.
pub fn apply(text: &str, chosen: &BTreeMap<String, String>) -> String {
    if chosen.is_empty() {
        return text.into();
    }
    text.lines()
        .map(|l| {
            let Some(o) = option_line(l) else { return l.to_string() };
            let Some(v) = chosen.get(o.name).filter(|v| o.values.contains(v) || **v == o.default) else { return l.to_string() };
            if o.values == ["true", "false"] {
                return if v == "true" { format!("#define {}", o.name) } else { format!("//#define {}", o.name) };
            }
            let head = l.trim_start();
            if head.starts_with("const") { format!("{}= {v};", &head[..head.find('=').unwrap_or(0)]) } else { format!("#define {} {v}", o.name) }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// One settings page, from `screen` / `screen.NAME`.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Option(String),
    Screen(String),
    Empty,
}

pub fn screens(props: &BTreeMap<String, String>, options: &[ShaderOption]) -> BTreeMap<String, Vec<Item>> {
    let mut out = BTreeMap::new();
    let mut listed = BTreeSet::new();
    for (k, v) in props {
        let name = match k.strip_prefix("screen") {
            Some("") => "",
            Some(n) if n.starts_with('.') && !n.ends_with(".columns") => &n[1..],
            _ => continue,
        };
        let items: Vec<Item> = v
            .split_whitespace()
            .filter_map(|w| match w {
                "<empty>" => Some(Item::Empty),
                "<profile>" | "*" => None,
                w if w.starts_with('[') => Some(Item::Screen(w.trim_matches(['[', ']']).into())),
                w => options.iter().any(|o| o.name == w).then(|| Item::Option(w.into())),
            })
            .collect();
        for i in &items {
            if let Item::Option(o) = i {
                listed.insert(o.clone());
            }
        }
        out.insert(name.to_string(), items);
    }
    let rest: Vec<Item> = options.iter().filter(|o| !listed.contains(&o.name)).map(|o| Item::Option(o.name.clone())).collect();
    if !rest.is_empty() && (!out.contains_key("") || props.get("screen").is_some_and(|s| s.split_whitespace().any(|w| w == "*"))) {
        out.entry(String::new()).or_insert_with(Vec::new).extend(rest);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_round_trip() {
        let src = "#define SHADOWS // Shadow maps\n//#define BLOOM\n#define QUALITY 2 // [1 2 3] Detail\nconst int shadowMapResolution = 1024; // [512 1024 2048]\n#define PI 3.14\n#define UNUSED\n#ifdef SHADOWS\n#endif\n#if defined(BLOOM)\n#endif";
        let f = Files(HashMap::from([("a.fsh".to_string(), src.to_string())]));
        let o = collect(&f);
        let names: Vec<_> = o.iter().map(|o| (o.name.as_str(), o.default.as_str())).collect();
        assert_eq!(names, [("BLOOM", "false"), ("QUALITY", "2"), ("SHADOWS", "true"), ("shadowMapResolution", "1024")]);
        let chosen = BTreeMap::from([("BLOOM", "true"), ("SHADOWS", "false"), ("QUALITY", "3"), ("shadowMapResolution", "2048")].map(|(a, b)| (a.to_string(), b.to_string())));
        let out = apply(src, &chosen);
        assert!(out.contains("//#define SHADOWS\n#define BLOOM\n#define QUALITY 3\nconst int shadowMapResolution = 2048;"), "{out}");
        assert_eq!(apply(src, &BTreeMap::from([("QUALITY".to_string(), "9; evil".to_string())])), src);
        let p = properties("# c\nscreen=<empty> SHADOWS [SUB] \\\n QUALITY\nscreen.SUB=BLOOM\n");
        let s = screens(&p, &o);
        assert_eq!(s[""], [Item::Empty, Item::Option("SHADOWS".into()), Item::Screen("SUB".into()), Item::Option("QUALITY".into())]);
    }
}
