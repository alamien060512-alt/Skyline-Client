//! GLSL preprocessor: `#include`, conditionals and macro expansion. Everything after this stage
//! works on plain tokens.

use anyhow::{Result, bail, ensure};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tok {
    Ident(String),
    /// Numbers and punctuation.
    Other(String),
}
impl Tok {
    pub fn text(&self) -> &str {
        match self {
            Self::Ident(s) | Self::Other(s) => s,
        }
    }
    pub fn is(&self, s: &str) -> bool {
        self.text() == s
    }
}

pub fn tokenize(line: &str) -> Vec<Tok> {
    let c: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let start = i;
        if c[i].is_whitespace() {
            i += 1;
            continue;
        }
        if c[i].is_alphabetic() || c[i] == '_' {
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            out.push(Tok::Ident(c[start..i].iter().collect()));
            continue;
        }
        if c[i].is_ascii_digit() || (c[i] == '.' && c.get(i + 1).is_some_and(char::is_ascii_digit)) {
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '.' || (matches!(c[i], '+' | '-') && matches!(c[i - 1], 'e' | 'E') && !c[start..i].contains(&'x'))) {
                i += 1;
            }
            out.push(Tok::Other(c[start..i].iter().collect()));
            continue;
        }
        const TWO: [&str; 19] = ["==", "!=", "<=", ">=", "&&", "||", "++", "--", "+=", "-=", "*=", "/=", "<<", ">>", "##", "%=", "&=", "|=", "^="];
        let two: String = c[i..(i + 2).min(c.len())].iter().collect();
        i += if TWO.contains(&two.as_str()) { 2 } else { 1 };
        out.push(Tok::Other(c[start..i].iter().collect()));
    }
    out
}

#[derive(Clone, Debug)]
struct Macro {
    params: Option<Vec<String>>,
    body: Vec<Tok>,
}

pub struct Preprocessor<'a> {
    pub read: &'a dyn Fn(&str) -> Option<String>,
    macros: HashMap<String, Macro>,
    /// Comments that carry OptiFine directives, e.g. `DRAWBUFFERS:01`.
    pub directives: Vec<String>,
}

/// Replaces comments by spaces, keeping line structure, and collects their text.
fn strip_comments(src: &str, comments: &mut Vec<String>) -> String {
    let mut out = String::with_capacity(src.len());
    let mut it = src.chars().peekable();
    while let Some(c) = it.next() {
        if c == '/' && it.peek() == Some(&'/') {
            let mut text = String::new();
            while it.peek().is_some_and(|c| *c != '\n') {
                text.extend(it.next());
            }
            comments.push(text);
        } else if c == '/' && it.peek() == Some(&'*') {
            it.next();
            let mut text = String::new();
            let mut prev = ' ';
            for c in it.by_ref() {
                if prev == '*' && c == '/' {
                    break;
                }
                if c == '\n' {
                    out.push('\n');
                }
                text.push(c);
                prev = c;
            }
            comments.push(text);
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    out
}

const MAX_TOKENS: usize = 4 << 20;

impl<'a> Preprocessor<'a> {
    pub fn new(read: &'a dyn Fn(&str) -> Option<String>) -> Self {
        Self { read, macros: HashMap::new(), directives: vec![] }
    }

    pub fn define(&mut self, name: &str, value: &str) {
        self.macros.insert(name.into(), Macro { params: None, body: tokenize(value) });
    }

    pub fn run(&mut self, path: &str) -> Result<Vec<Tok>> {
        let mut out = Vec::new();
        self.file(path, 0, &mut out)?;
        Ok(out)
    }

    fn file(&mut self, path: &str, depth: usize, out: &mut Vec<Tok>) -> Result<()> {
        ensure!(depth < 64, "#include nesting is too deep at {path}");
        let Some(src) = (self.read)(path) else { bail!("{path} is missing") };
        let src = src.replace("\r\n", "\n").replace("\\\n", " ");
        // Directives inside inactive branches must not count, so comments are matched per line.
        let clean = strip_comments(&src, &mut Vec::new());
        // (this branch active, some branch already taken, parent active)
        let mut stack: Vec<(bool, bool, bool)> = Vec::new();
        for (line, raw) in clean.lines().zip(src.lines()) {
            let active = stack.last().is_none_or(|s| s.0);
            let t = line.trim_start();
            let Some(d) = t.strip_prefix('#') else {
                if active {
                    if raw.contains("DRAWBUFFERS:") || raw.contains("RENDERTARGETS:") {
                        self.directives.push(raw.to_string());
                    }
                    let toks = tokenize(line);
                    self.expand(&toks, &mut HashSet::new(), out)?;
                    ensure!(out.len() < MAX_TOKENS, "shader is too large");
                }
                continue;
            };
            let d = d.trim();
            let (name, rest) = d.split_once(|c: char| c.is_whitespace() || c == '(' || c == '"' || c == '<').map_or((d, ""), |(n, _)| (n, &d[n.len()..]));
            let rest = rest.trim();
            match name {
                "ifdef" | "ifndef" | "if" => {
                    let v = active
                        && match name {
                            "ifdef" => self.macros.contains_key(rest),
                            "ifndef" => !self.macros.contains_key(rest),
                            _ => self.condition(rest)?,
                        };
                    stack.push((v, v, active));
                }
                "elif" => {
                    let Some(&(_, taken, parent)) = stack.last() else { bail!("{path}: #elif without #if") };
                    let v = parent && !taken && self.condition(rest)?;
                    *stack.last_mut().expect("checked") = (v, taken || v, parent);
                }
                "else" => {
                    let Some(s) = stack.last_mut() else { bail!("{path}: #else without #if") };
                    *s = (s.2 && !s.1, true, s.2);
                }
                "endif" => {
                    ensure!(stack.pop().is_some(), "{path}: #endif without #if");
                }
                _ if !active => {}
                "include" => {
                    let target = rest.trim_matches(['"', '<', '>', ' ']);
                    self.file(&resolve(path, target), depth + 1, out)?;
                }
                "define" => self.parse_define(rest),
                "undef" => {
                    self.macros.remove(rest);
                }
                "error" => bail!("{path}: #error {rest}"),
                _ => {} // version, extension, pragma, line
            }
        }
        ensure!(stack.is_empty(), "{path}: missing #endif");
        Ok(())
    }

    fn parse_define(&mut self, rest: &str) {
        let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(rest.len());
        let (name, tail) = rest.split_at(end);
        // Function-like only when the parenthesis touches the name.
        if let Some(t) = tail.strip_prefix('(')
            && let Some((params, body)) = t.split_once(')')
        {
            let params = params.split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect();
            self.macros.insert(name.into(), Macro { params: Some(params), body: tokenize(body) });
        } else {
            self.macros.insert(name.into(), Macro { params: None, body: tokenize(tail) });
        }
    }

    fn expand(&self, toks: &[Tok], hide: &mut HashSet<String>, out: &mut Vec<Tok>) -> Result<()> {
        let mut i = 0;
        while i < toks.len() {
            ensure!(out.len() < MAX_TOKENS, "macro expansion is too large");
            let Tok::Ident(name) = &toks[i] else {
                out.push(toks[i].clone());
                i += 1;
                continue;
            };
            let Some(m) = self.macros.get(name).filter(|_| !hide.contains(name)) else {
                out.push(toks[i].clone());
                i += 1;
                continue;
            };
            let body = match &m.params {
                None => {
                    i += 1;
                    m.body.clone()
                }
                Some(params) => {
                    let Some((args, next)) = arguments(toks, i + 1) else {
                        out.push(toks[i].clone());
                        i += 1;
                        continue;
                    };
                    i = next;
                    let mut full = Vec::new();
                    for a in &args {
                        let mut e = Vec::new();
                        self.expand(a, hide, &mut e)?;
                        full.push(e);
                    }
                    m.body.iter().flat_map(|t| match params.iter().position(|p| t.is(p)) {
                        Some(k) => full.get(k).cloned().unwrap_or_default(),
                        None => vec![t.clone()],
                    }).collect()
                }
            };
            // `a ## b`
            let mut pasted: Vec<Tok> = Vec::with_capacity(body.len());
            let mut it = body.into_iter();
            while let Some(t) = it.next() {
                if t.is("##")
                    && let (Some(a), Some(b)) = (pasted.pop(), it.next())
                {
                    pasted.extend(tokenize(&format!("{}{}", a.text(), b.text())));
                } else {
                    pasted.push(t);
                }
            }
            hide.insert(name.clone());
            self.expand(&pasted, hide, out)?;
            hide.remove(name);
        }
        Ok(())
    }

    fn condition(&self, expr: &str) -> Result<bool> {
        // `defined` is resolved before macros expand.
        let raw = tokenize(expr);
        let mut toks = Vec::new();
        let mut i = 0;
        while i < raw.len() {
            if raw[i].is("defined") {
                let paren = raw.get(i + 1).is_some_and(|t| t.is("("));
                let name = raw.get(i + 1 + usize::from(paren)).map(|t| t.text().to_string()).unwrap_or_default();
                toks.push(Tok::Other(i32::from(self.macros.contains_key(&name)).to_string()));
                i += if paren { 4 } else { 2 };
            } else {
                toks.push(raw[i].clone());
                i += 1;
            }
        }
        let mut full = Vec::new();
        self.expand(&toks, &mut HashSet::new(), &mut full)?;
        let mut p = Expr { toks: &full, at: 0 };
        let v = p.binary(0)?;
        ensure!(p.at == full.len(), "cannot evaluate #if {expr}");
        Ok(v != 0.0)
    }
}

/// Splits `( a, b(c, d) )` starting at `at`; returns the arguments and the index after `)`.
pub fn arguments(toks: &[Tok], at: usize) -> Option<(Vec<Vec<Tok>>, usize)> {
    if !toks.get(at)?.is("(") {
        return None;
    }
    let mut args = vec![vec![]];
    let mut depth = 0;
    for (i, t) in toks.iter().enumerate().skip(at) {
        match t.text() {
            "(" | "[" | "{" => {
                depth += 1;
                if depth == 1 {
                    continue;
                }
            }
            ")" | "]" | "}" => {
                depth -= 1;
                if depth == 0 {
                    if args.len() == 1 && args[0].is_empty() {
                        args.clear();
                    }
                    return Some((args, i + 1));
                }
            }
            "," if depth == 1 => {
                args.push(vec![]);
                continue;
            }
            _ => {}
        }
        args.last_mut().expect("never empty").push(t.clone());
    }
    None
}

/// `/lib/x.glsl` is relative to `shaders/`, anything else to the including file.
fn resolve(from: &str, target: &str) -> String {
    let joined = match target.strip_prefix('/') {
        Some(t) => t.to_string(),
        None => format!("{}{target}", from.rfind('/').map_or("", |i| &from[..=i])),
    };
    let mut parts: Vec<&str> = Vec::new();
    for p in joined.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

struct Expr<'a> {
    toks: &'a [Tok],
    at: usize,
}

impl Expr<'_> {
    fn binary(&mut self, min: u8) -> Result<f64> {
        let mut a = self.unary()?;
        while let Some(t) = self.toks.get(self.at) {
            let op = t.text();
            let prec = match op {
                "||" => 1,
                "&&" => 2,
                "|" | "^" => 3,
                "&" => 4,
                "==" | "!=" => 5,
                "<" | ">" | "<=" | ">=" => 6,
                "<<" | ">>" => 7,
                "+" | "-" => 8,
                "*" | "/" | "%" => 9,
                _ => break,
            };
            if prec <= min {
                break;
            }
            self.at += 1;
            let b = self.binary(prec)?;
            let t = |v: bool| f64::from(u8::from(v));
            let (ia, ib) = (a as i64, b as i64);
            a = match op {
                "||" => t(a != 0.0 || b != 0.0),
                "&&" => t(a != 0.0 && b != 0.0),
                "|" => (ia | ib) as f64,
                "^" => (ia ^ ib) as f64,
                "&" => (ia & ib) as f64,
                "==" => t(a == b),
                "!=" => t(a != b),
                "<" => t(a < b),
                ">" => t(a > b),
                "<=" => t(a <= b),
                ">=" => t(a >= b),
                "<<" => ia.wrapping_shl(ib as u32) as f64,
                ">>" => ia.wrapping_shr(ib as u32) as f64,
                "+" => a + b,
                "-" => a - b,
                "*" => a * b,
                "%" if ib != 0 => (ia % ib) as f64,
                "/" if b != 0.0 => a / b,
                _ => bail!("division by zero in #if"),
            };
        }
        Ok(a)
    }

    fn unary(&mut self) -> Result<f64> {
        let Some(t) = self.toks.get(self.at) else { bail!("incomplete #if expression") };
        self.at += 1;
        Ok(match t {
            Tok::Other(s) => match s.as_str() {
                "!" => f64::from(u8::from(self.unary()? == 0.0)),
                "-" => -self.unary()?,
                "+" => self.unary()?,
                "(" => {
                    let v = self.binary(0)?;
                    ensure!(self.toks.get(self.at).is_some_and(|t| t.is(")")), "missing ) in #if");
                    self.at += 1;
                    v
                }
                n => number(n)?,
            },
            Tok::Ident(s) => f64::from(u8::from(s == "true")), // undefined names are 0
        })
    }
}

fn number(s: &str) -> Result<f64> {
    let t = s.trim_end_matches(['u', 'U', 'f', 'F', 'l', 'L']);
    if let Some(h) = s.strip_prefix("0x") {
        return Ok(i64::from_str_radix(h.trim_end_matches(['u', 'U']), 16)? as f64);
    }
    Ok(t.parse()?)
}

/// Joins tokens into source with a newline after statements, for readable errors.
pub fn join(toks: &[Tok]) -> String {
    let mut s = String::new();
    for t in toks {
        s.push_str(t.text());
        s.push(if matches!(t.text(), ";" | "{" | "}") { '\n' } else { ' ' });
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(files: &[(&str, &str)]) -> Result<String> {
        let read = |p: &str| files.iter().find(|f| f.0 == p).map(|f| f.1.to_string());
        let mut pp = Preprocessor::new(&read);
        pp.define("MC_VERSION", "11605");
        Ok(join(&pp.run(files[0].0)?))
    }

    #[test]
    fn includes_conditionals_macros() {
        let out = run(&[
            ("a.fsh", "#version 120\n#include \"/lib/b.glsl\"\n#if MC_VERSION >= 11300 && !defined NOPE\nX(1.0, f(2, 3)) // DRAWBUFFERS:9\n#elif 1\nbad\n#else\nbad\n#endif\nY"),
            ("lib/b.glsl", "#define X(a,b) (a + b)\n#define Y Z\n#define Z Y 1\n#include \"c.glsl\"\n"),
            ("lib/c.glsl", "/* multi\nline */ float q;"),
        ])
        .unwrap();
        assert_eq!(out.split_whitespace().collect::<Vec<_>>().join(" "), "float q ; ( 1.0 + f ( 2 , 3 ) ) Y 1");
    }

    #[test]
    fn errors() {
        assert!(run(&[("a", "#if 1\n")]).is_err());
        assert!(run(&[("a", "#include \"a\"\n")]).is_err());
        assert!(run(&[("a", "#if (1\n#endif")]).is_err());
        assert_eq!(run(&[("a", "#if 0\n#error no\n#endif\nok")]).unwrap().trim(), "ok");
    }

    #[test]
    fn number_tokens() {
        let t: Vec<String> = tokenize("1.0e-5*x-.5f+0xFFu").iter().map(|t| t.text().to_string()).collect();
        assert_eq!(t, ["1.0e-5", "*", "x", "-", ".5f", "+", "0xFFu"]);
    }
}
