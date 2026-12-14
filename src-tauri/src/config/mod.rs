//! Editor visual de ajustes: genera un esquema (secciones, campos, tipos, rangos, opciones)
//! a partir de los comentarios de los propios ficheros de configuración y aplica cambios
//! editando solo los valores en su sitio (comentarios, orden y contenido ajeno intactos).

mod comment;
mod curated;
mod lua;

use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fmt {
    Ini,
    Lua,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lit {
    Bool,
    Int,
    Float,
    Str,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub path: String,
    /// Primera tabla (Lua) a la que pertenece; vacío en el nivel superior y en INI.
    pub table: String,
    pub comment: Vec<String>,
    pub lit: Lit,
    pub raw: String,
    pub span: Range<usize>,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct TableMeta {
    pub path: String,
    pub comment: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct EnumOption {
    pub value: i64,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum FieldKind {
    Bool,
    Int { min: Option<f64>, max: Option<f64>, step: f64 },
    Float { min: Option<f64>, max: Option<f64>, step: f64 },
    Enum { options: Vec<EnumOption> },
    Text,
    Password,
    List { separator: String },
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Field {
    pub path: String,
    pub label: String,
    pub description: String,
    pub kind: FieldKind,
    pub value: Value,
    pub default: Option<Value>,
    pub secret: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Section {
    pub id: String,
    pub label: String,
    pub icon: Option<String>,
    pub fields: Vec<Field>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ConfigDoc {
    pub id: String,
    pub label: String,
    pub file_id: String,
    pub sections: Vec<Section>,
    /// Si no se pudo leer el fichero (el editor de texto sigue disponible).
    pub error: Option<String>,
}

impl ConfigDoc {
    pub fn empty(id: &str, label: &str, file_id: &str, error: &str) -> Self {
        ConfigDoc { id: id.into(), label: label.into(), file_id: file_id.into(), sections: vec![], error: Some(error.into()) }
    }
}

// ---------- lectura ----------

pub fn parse_ini(text: &str) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    let mut comment: Vec<String> = Vec::new();
    let mut off = 0usize;
    for line in text.split_inclusive('\n') {
        let start = off;
        off += line.len();
        let body = line.trim_end_matches(['\n', '\r']);
        let t = body.trim_start();
        if t.is_empty() {
            comment.clear();
            continue;
        }
        if t.starts_with('#') || t.starts_with(';') {
            comment.push(t.trim_start_matches(['#', ';']).trim().to_string());
            continue;
        }
        if t.starts_with('[') {
            comment.clear();
            continue;
        }
        let Some(eq) = body.find('=') else {
            comment.clear();
            continue;
        };
        let key = body[..eq].trim().to_string();
        let vstart = start + eq + 1;
        let vend = start + body.len();
        let raw = text[vstart..vend].trim().to_string();
        let cm = std::mem::take(&mut comment);
        if out.iter().any(|e| e.path == key) {
            continue;
        }
        let lit = if raw.eq_ignore_ascii_case("true") || raw.eq_ignore_ascii_case("false") {
            Lit::Bool
        } else if raw.parse::<i64>().is_ok() {
            Lit::Int
        } else if raw.contains('.') && raw.parse::<f64>().is_ok() {
            Lit::Float
        } else {
            Lit::Str
        };
        out.push(Entry { path: key, table: String::new(), comment: cm, lit, raw, span: vstart..vend });
    }
    out
}

fn decimals(s: &str) -> usize {
    s.split_once('.').map(|(_, f)| f.len()).unwrap_or(0)
}

fn num(s: &Option<String>) -> Option<f64> {
    s.as_deref().and_then(|v| v.parse().ok())
}

fn json_num(v: f64, int: bool) -> Value {
    if int {
        Value::from(v as i64)
    } else {
        serde_json::Number::from_f64(v).map(Value::Number).unwrap_or(Value::Null)
    }
}

fn leaf(path: &str) -> &str {
    path.rsplit('.').next().unwrap_or(path)
}

/// Decide el tipo de control de un ajuste y calcula su valor y su valor por defecto.
fn decide(e: &Entry, fmt: Fmt, p: &comment::Parsed) -> (FieldKind, Value, Option<Value>) {
    let key = leaf(&e.path);
    let rawv = match (fmt, e.lit) {
        (Fmt::Lua, Lit::Str) => lua::unquote(&e.raw),
        _ => e.raw.clone(),
    };
    let sdef = p.default.clone().unwrap_or_default();
    if curated::is_secret(key) {
        return (FieldKind::Password, Value::String(rawv), None);
    }
    let forced_text = fmt == Fmt::Ini && curated::force_text(key);
    let lit = if forced_text { Lit::Str } else { e.lit };
    match lit {
        Lit::Bool => {
            let b = rawv.eq_ignore_ascii_case("true");
            let d = match sdef.to_ascii_lowercase().as_str() {
                "true" | "verdadero" => Some(true),
                "false" | "falso" => Some(false),
                _ => None,
            };
            (FieldKind::Bool, Value::Bool(b), d.map(Value::Bool))
        }
        Lit::Int | Lit::Float => {
            let v: f64 = rawv.parse().unwrap_or(0.0);
            if lit == Lit::Int && !p.options.is_empty() {
                let options: Vec<EnumOption> = p.options.iter().map(|(n, l)| EnumOption { value: *n, label: l.clone() }).collect();
                let d = p
                    .options
                    .iter()
                    .find(|(_, l)| l.eq_ignore_ascii_case(&sdef))
                    .map(|(n, _)| *n)
                    .or_else(|| sdef.trim().parse::<i64>().ok().filter(|n| p.options.iter().any(|(k, _)| k == n)));
                return (FieldKind::Enum { options }, Value::from(v as i64), d.map(Value::from));
            }
            let dec = [&p.min, &p.max].iter().filter_map(|x| x.as_deref()).map(decimals).max().unwrap_or(0).max(decimals(&sdef));
            let is_float = lit == Lit::Float || dec > 0;
            let min = num(&p.min);
            let max = num(&p.max);
            let d = sdef.trim().parse::<f64>().ok().map(|d| json_num(d, !is_float));
            if is_float {
                let dec = dec.max(decimals(&e.raw)).max(1);
                let step = 10f64.powi(-(dec as i32));
                (FieldKind::Float { min, max, step }, json_num(v, false), d)
            } else {
                (FieldKind::Int { min, max, step: 1.0 }, json_num(v, true), d)
            }
        }
        Lit::Str => {
            let dv = (!sdef.is_empty()).then(|| Value::String(sdef.clone()));
            match curated::list_separator(key) {
                Some(sep) => (FieldKind::List { separator: sep.into() }, Value::String(rawv), dv),
                None => (FieldKind::Text, Value::String(rawv), dv),
            }
        }
    }
}

fn humanize(s: &str) -> String {
    let mut out = String::new();
    let cs: Vec<char> = s.chars().collect();
    for (i, c) in cs.iter().enumerate() {
        if i > 0 && c.is_uppercase() && (cs[i - 1].is_lowercase() || cs[i - 1].is_ascii_digit()) {
            out.push(' ');
        }
        out.push(*c);
    }
    out
}

fn fallback_label(desc: &str, key: &str) -> String {
    let d = desc.trim();
    if d.is_empty() {
        return humanize(key);
    }
    let end = d
        .char_indices()
        .find(|(i, c)| (*c == '.' && d[i + 1..].starts_with(|n: char| n.is_whitespace()) ) || *c == ':')
        .map(|(i, _)| i)
        .unwrap_or(d.len());
    let s = d[..end].trim().trim_end_matches('.').trim();
    if s.chars().count() <= 60 {
        return s.to_string();
    }
    let cut: String = s.chars().take(60).collect();
    let cut = cut.rsplit_once(' ').map(|(a, _)| a.to_string()).unwrap_or(cut);
    format!("{}…", cut.trim_end_matches([',', ';', ':']))
}

fn make_field(e: &Entry, fmt: Fmt) -> Field {
    let p = comment::parse(&e.comment);
    let (kind, value, default) = decide(e, fmt, &p);
    let label = curated::lookup(fmt == Fmt::Lua, &e.path)
        .map(|(_, l)| l.to_string())
        .unwrap_or_else(|| fallback_label(&p.desc, leaf(&e.path)));
    Field {
        secret: matches!(kind, FieldKind::Password),
        path: e.path.clone(),
        label,
        description: p.desc,
        kind,
        value,
        default,
    }
}

pub fn build_ini_doc(id: &str, label: &str, file_id: &str, text: &str) -> ConfigDoc {
    let entries = parse_ini(text);
    build(id, label, file_id, Fmt::Ini, &entries, &[])
}

pub fn build_lua_doc(id: &str, label: &str, file_id: &str, text: &str) -> ConfigDoc {
    match lua::parse(text) {
        Ok(d) => build(id, label, file_id, Fmt::Lua, &d.entries, &d.tables),
        Err(e) => ConfigDoc::empty(id, label, file_id, &format!("No se pudo interpretar el archivo ({e}). Puedes editarlo como texto.")),
    }
}

fn build(id: &str, label: &str, file_id: &str, fmt: Fmt, entries: &[Entry], _tables: &[TableMeta]) -> ConfigDoc {
    let is_lua = fmt == Fmt::Lua;
    let mut by: Vec<(String, Vec<Field>)> = Vec::new();
    for e in entries {
        if is_lua && e.path == "VERSION" {
            continue;
        }
        let sec = match curated::lookup(is_lua, &e.path) {
            Some((s, _)) => s.to_string(),
            None if is_lua => curated::guess_lua(&e.path, &e.table),
            None => curated::guess_ini(&e.path).to_string(),
        };
        let f = make_field(e, fmt);
        match by.iter_mut().find(|(s, _)| *s == sec) {
            Some((_, v)) => v.push(f),
            None => by.push((sec, vec![f])),
        }
    }
    by.sort_by_key(|(s, _)| curated::section_order(is_lua, s));
    let sections = by
        .into_iter()
        .map(|(sid, fields)| {
            let label = curated::section_label(is_lua, &sid)
                .map(String::from)
                .unwrap_or_else(|| if sid == "other" { "Otros".into() } else { humanize(&capitalize(&sid)) });
            Section { id: sid, label, icon: None, fields }
        })
        .collect();
    ConfigDoc { id: id.into(), label: label.into(), file_id: file_id.into(), sections, error: None }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

// ---------- escritura ----------

fn fmt_float(v: f64, step: f64) -> String {
    let dec = ((-step.log10()).round() as i32).clamp(1, 8) as usize;
    let s = format!("{v:.dec$}");
    let t = s.trim_end_matches('0');
    if t.ends_with('.') { format!("{t}0") } else { t.to_string() }
}

fn as_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn encode(f: &Field, v: &Value, fmt: Fmt) -> Result<String, String> {
    let l = &f.label;
    let bad = |m: &str| Err(format!("{l}: {m}"));
    match &f.kind {
        FieldKind::Bool => match v {
            Value::Bool(b) => Ok(b.to_string()),
            Value::String(s) if s == "true" || s == "false" => Ok(s.clone()),
            _ => bad("debe ser sí o no"),
        },
        FieldKind::Int { min, max, .. } => {
            let Some(n) = as_f64(v) else { return bad("debe ser un número") };
            if n.fract() != 0.0 {
                return bad("debe ser un número entero");
            }
            check_range(l, n, *min, *max)?;
            Ok(format!("{}", n as i64))
        }
        FieldKind::Float { min, max, step } => {
            let Some(n) = as_f64(v) else { return bad("debe ser un número") };
            if !n.is_finite() {
                return bad("número no válido");
            }
            check_range(l, n, *min, *max)?;
            Ok(fmt_float(n, *step))
        }
        FieldKind::Enum { options } => {
            let Some(n) = as_f64(v).filter(|n| n.fract() == 0.0) else { return bad("opción no válida") };
            if !options.iter().any(|o| o.value == n as i64) {
                return bad("opción no válida");
            }
            Ok(format!("{}", n as i64))
        }
        FieldKind::Text | FieldKind::Password | FieldKind::List { .. } => {
            let s = match v {
                Value::String(s) => s.clone(),
                Value::Array(a) => {
                    let sep = if let FieldKind::List { separator } = &f.kind { separator.as_str() } else { "," };
                    a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(sep)
                }
                _ => return bad("debe ser texto"),
            };
            if fmt == Fmt::Ini {
                if s.contains('\n') || s.contains('\r') {
                    return bad("no puede tener saltos de línea");
                }
                Ok(s)
            } else {
                Ok(lua::quote(&s))
            }
        }
    }
}

fn check_range(label: &str, n: f64, min: Option<f64>, max: Option<f64>) -> Result<(), String> {
    const EPS: f64 = 1e-9;
    match (min, max) {
        (Some(a), Some(b)) if n < a - EPS || n > b + EPS => Err(format!("{label}: debe estar entre {} y {}", fmt_num(a), fmt_num(b))),
        (Some(a), _) if n < a - EPS => Err(format!("{label}: mínimo {}", fmt_num(a))),
        (_, Some(b)) if n > b + EPS => Err(format!("{label}: máximo {}", fmt_num(b))),
        _ => Ok(()),
    }
}

fn fmt_num(n: f64) -> String {
    if n.fract() == 0.0 { format!("{}", n as i64) } else { format!("{n}") }
}

/// Aplica `changes` (ruta -> valor) al texto del fichero y devuelve el texto nuevo.
/// Todo se valida antes de tocar nada.
pub fn apply_changes(fmt: Fmt, text: &str, changes: &HashMap<String, Value>) -> Result<String, String> {
    let entries = match fmt {
        Fmt::Ini => parse_ini(text),
        Fmt::Lua => lua::parse(text)?.entries,
    };
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let mut keys: Vec<&String> = changes.keys().collect();
    keys.sort();
    for k in keys {
        let e = entries.iter().find(|e| &e.path == k).ok_or_else(|| format!("Ajuste desconocido: {k}"))?;
        let f = make_field(e, fmt);
        let new = encode(&f, &changes[k], fmt)?;
        if new != e.raw {
            // INI: conserva los espacios que rodean al valor.
            let span = if fmt == Fmt::Ini {
                let seg = &text[e.span.clone()];
                let lead = seg.len() - seg.trim_start().len();
                let trail = seg.len() - seg.trim_end().len();
                if seg.trim().is_empty() { e.span.start..e.span.start } else { e.span.start + lead..e.span.end - trail }
            } else {
                e.span.clone()
            };
            edits.push((span, new));
        }
    }
    edits.sort_by_key(|(r, _)| std::cmp::Reverse(r.start));
    let mut out = text.to_string();
    for (r, s) in edits {
        out.replace_range(r, &s);
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
