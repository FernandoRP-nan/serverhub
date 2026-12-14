//! Lector tolerante de tablas Lua (formato de SandboxVars): tablas anidadas, números,
//! booleanos, cadenas, comas finales y comentarios. Recuerda dónde está cada valor para
//! poder editarlo en su sitio sin tocar el resto del fichero.

use super::{Entry, Lit, TableMeta};

pub struct LuaDoc {
    pub entries: Vec<Entry>,
    pub tables: Vec<TableMeta>,
}

struct P<'a> {
    s: &'a str,
    b: &'a [u8],
    i: usize,
    comments: Vec<String>,
    out: LuaDoc,
}

fn is_ident_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_'
}
fn is_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

pub fn parse(text: &str) -> Result<LuaDoc, String> {
    let mut p = P { s: text, b: text.as_bytes(), i: 0, comments: vec![], out: LuaDoc { entries: vec![], tables: vec![] } };
    p.skip();
    // `SandboxVars = {`
    if p.i < p.b.len() && is_ident_start(p.b[p.i]) {
        p.ident();
        p.skip();
        if p.peek() != Some(b'=') {
            return Err(p.err("se esperaba «=» tras el nombre de la tabla"));
        }
        p.i += 1;
        p.skip();
    }
    if p.peek() != Some(b'{') {
        return Err(p.err("se esperaba «{»"));
    }
    p.i += 1;
    p.comments.clear();
    p.body(&mut Vec::new())?;
    Ok(p.out)
}

impl<'a> P<'a> {
    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }
    fn err(&self, msg: &str) -> String {
        let line = self.s[..self.i.min(self.s.len())].matches('\n').count() + 1;
        format!("Línea {line}: {msg}")
    }

    /// Salta espacios y comentarios; los `--` de línea se acumulan en `comments`.
    fn skip(&mut self) {
        loop {
            while self.i < self.b.len() && self.b[self.i].is_ascii_whitespace() {
                self.i += 1;
            }
            if self.s[self.i..].starts_with("--") {
                let rest = &self.s[self.i + 2..];
                if let Some(after) = rest.strip_prefix('[') {
                    let eqs = after.bytes().take_while(|c| *c == b'=').count();
                    if after[eqs..].starts_with('[') {
                        let close = format!("]{}]", "=".repeat(eqs));
                        self.i = match rest.find(&close) {
                            Some(p) => self.i + 2 + p + close.len(),
                            None => self.b.len(),
                        };
                        self.comments.clear();
                        continue;
                    }
                }
                let end = rest.find('\n').map(|p| self.i + 2 + p).unwrap_or(self.b.len());
                let line = self.s[self.i..end].trim_start_matches('-').trim().trim_end_matches('\r');
                self.comments.push(line.to_string());
                self.i = end;
                continue;
            }
            break;
        }
    }

    fn ident(&mut self) -> String {
        let st = self.i;
        while self.i < self.b.len() && is_ident(self.b[self.i]) {
            self.i += 1;
        }
        self.s[st..self.i].to_string()
    }

    fn body(&mut self, prefix: &mut Vec<String>) -> Result<(), String> {
        loop {
            self.skip();
            let Some(c) = self.peek() else { return Err(self.err("tabla sin cerrar")) };
            match c {
                b'}' => {
                    self.i += 1;
                    self.comments.clear();
                    return Ok(());
                }
                b',' | b';' => self.i += 1,
                c if is_ident_start(c) => {
                    let save = self.i;
                    let name = self.ident();
                    let comment = std::mem::take(&mut self.comments);
                    self.skip();
                    if self.peek() == Some(b'=') && self.b.get(self.i + 1) != Some(&b'=') {
                        self.i += 1;
                        self.skip();
                        self.comments.clear();
                        self.value(Some((name, comment)), prefix)?;
                    } else {
                        // valor suelto de lista (true/false/nil): se ignora
                        self.i = save;
                        self.ident();
                        self.comments.clear();
                    }
                }
                _ => {
                    self.comments.clear();
                    self.value(None, prefix)?;
                }
            }
        }
    }

    fn value(&mut self, key: Option<(String, Vec<String>)>, prefix: &mut Vec<String>) -> Result<(), String> {
        let Some(c) = self.peek() else { return Err(self.err("valor esperado")) };
        let st = self.i;
        let (lit, skip_entry) = match c {
            b'{' => {
                self.i += 1;
                if let Some((name, comment)) = key {
                    prefix.push(name);
                    self.out.tables.push(TableMeta { path: prefix.join("."), comment });
                    self.body(prefix)?;
                    prefix.pop();
                } else {
                    let mut p2 = prefix.clone();
                    self.body(&mut p2)?;
                }
                return Ok(());
            }
            b'"' | b'\'' => {
                self.i += 1;
                loop {
                    match self.peek() {
                        None | Some(b'\n') => return Err(self.err("cadena sin cerrar")),
                        Some(b'\\') => self.i += 2,
                        Some(q) if q == c => {
                            self.i += 1;
                            break;
                        }
                        _ => self.i += 1,
                    }
                }
                (Lit::Str, false)
            }
            c if c.is_ascii_digit() || c == b'-' || c == b'+' || c == b'.' => {
                self.i += 1;
                while let Some(d) = self.peek() {
                    let prev = self.b[self.i - 1];
                    if d.is_ascii_alphanumeric() || d == b'.' || ((d == b'-' || d == b'+') && (prev == b'e' || prev == b'E')) {
                        self.i += 1;
                    } else {
                        break;
                    }
                }
                let t = &self.s[st..self.i];
                if t.parse::<i64>().is_ok() {
                    (Lit::Int, false)
                } else if t.parse::<f64>().is_ok() {
                    (Lit::Float, false)
                } else {
                    return Err(self.err(&format!("número no válido «{t}»")));
                }
            }
            c if is_ident_start(c) => {
                let w = self.ident();
                match w.as_str() {
                    "true" | "false" => (Lit::Bool, false),
                    "nil" => (Lit::Bool, true),
                    _ => return Err(self.err(&format!("expresión no soportada «{w}»"))),
                }
            }
            _ => return Err(self.err("valor no soportado")),
        };
        if let (Some((name, comment)), false) = (key, skip_entry) {
            let mut path = prefix.clone();
            path.push(name);
            self.out.entries.push(Entry {
                path: path.join("."),
                table: prefix.first().cloned().unwrap_or_default(),
                comment,
                lit,
                raw: self.s[st..self.i].to_string(),
                span: st..self.i,
            });
        }
        Ok(())
    }
}

pub fn unquote(raw: &str) -> String {
    let inner = &raw[1..raw.len().saturating_sub(1).max(1)];
    let mut out = String::new();
    let mut it = inner.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some(o) => out.push(o),
            None => {}
        }
    }
    out
}

pub fn quote(v: &str) -> String {
    let mut out = String::from("\"");
    for c in v.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nested_with_comments() {
        let t = "SandboxVars = {\n    VERSION = 6,\n    -- Desc A\n    -- 1 = Uno\n    A = 1,\n    T = {\n        -- d\n        B = 1.5,\n        S = \"x, \\\"y\\\"\",\n    },\n    C = true\n}\n";
        let d = parse(t).unwrap();
        let paths: Vec<_> = d.entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, ["VERSION", "A", "T.B", "T.S", "C"]);
        assert_eq!(d.entries[1].comment, ["Desc A", "1 = Uno"]);
        assert_eq!(d.entries[2].table, "T");
        assert_eq!(unquote(&d.entries[3].raw), "x, \"y\"");
        assert_eq!(&t[d.entries[2].span.clone()], "1.5");
        assert_eq!(d.tables.len(), 1);
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse("SandboxVars = { A = foo() }").is_err());
        assert!(parse("SandboxVars = { A = 1,").is_err());
    }
}
