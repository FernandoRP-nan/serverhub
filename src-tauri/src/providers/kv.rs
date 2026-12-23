//! Piezas para los juegos cuya configuración no es un `.ini` simple: lista `Clave=Valor` de Palworld
//! (`OptionSettings=(...)`) y propiedades XML de 7 Days to Die. Generan el esquema del editor visual
//! a partir de pares clave/valor y aplican cambios devolviendo el texto nuevo.

use super::common::Meta;
use crate::config::{ConfigDoc, EnumOption, Field, FieldKind, Section};
use serde_json::Value;
use std::collections::HashMap;

/// Secretos que el editor muestra como contraseña.
const SECRET_HINTS: [&str; 2] = ["password", "passwd"];

fn is_secret(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    SECRET_HINTS.iter().any(|h| k.contains(h))
}

/// Campo del editor a partir del valor en bruto (`True`, `12`, `0.5`, `"texto"`, `texto`).
pub fn field_for(key: &str, raw: &str, label: &str, desc: &str) -> Field {
    let t = raw.trim();
    let unq = t.trim_matches('"');
    let (kind, value) = if t.eq_ignore_ascii_case("true") || t.eq_ignore_ascii_case("false") {
        (FieldKind::Bool, Value::Bool(t.eq_ignore_ascii_case("true")))
    } else if is_secret(key) {
        (FieldKind::Password, Value::String(unq.to_string()))
    } else if let Ok(i) = t.parse::<i64>() {
        (FieldKind::Int { min: None, max: None, step: 1.0 }, Value::from(i))
    } else if let (Ok(f), true) = (t.parse::<f64>(), t.contains('.')) {
        (FieldKind::Float { min: None, max: None, step: 0.1 }, Value::from(f))
    } else {
        (FieldKind::Text, Value::String(unq.to_string()))
    };
    Field {
        path: key.to_string(),
        label: if label.is_empty() { key.to_string() } else { label.to_string() },
        description: desc.to_string(),
        kind,
        value,
        default: None,
        secret: is_secret(key),
    }
}

/// Convierte el valor del editor en el texto del fichero según el estilo del original.
pub fn encode(old_raw: &str, v: &Value, quote_text: bool) -> Result<String, String> {
    Ok(match v {
        Value::Bool(b) => {
            // Conserva la forma de escribir del fichero (True/False o true/false).
            if old_raw.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
                if *b { "True" } else { "False" }.to_string()
            } else {
                b.to_string()
            }
        }
        Value::Number(n) => n.to_string(),
        Value::String(s) => {
            if s.contains(['\n', '\r']) {
                return Err("El valor no puede tener saltos de línea".into());
            }
            if quote_text {
                if s.contains('"') {
                    return Err("El valor no puede llevar comillas".into());
                }
                format!("\"{s}\"")
            } else {
                s.clone()
            }
        }
        _ => return Err("Valor no válido".into()),
    })
}

/// Documento del editor visual: `pairs` en el orden del fichero; `metas` da secciones y etiquetas en español.
pub fn doc_from_pairs(
    id: &str,
    label: &str,
    file_id: &str,
    pairs: &[(String, String)],
    sections: &[(&str, &str)],
    metas: &[Meta],
    quoted_is_text: bool,
) -> ConfigDoc {
    let mut out: Vec<Section> = sections
        .iter()
        .map(|(i, l)| Section { id: i.to_string(), label: l.to_string(), icon: None, fields: vec![] })
        .collect();
    let mut other = Section { id: "other".into(), label: "Otros".into(), icon: None, fields: vec![] };
    for (k, raw) in pairs {
        let meta = metas.iter().find(|m| m.0 == k);
        let mut f = field_for(k, raw, meta.map(|m| m.2).unwrap_or(""), meta.map(|m| m.3).unwrap_or(""));
        // Un texto entre comillas que parece número sigue siendo texto.
        if quoted_is_text && raw.trim().starts_with('"') && !matches!(f.kind, FieldKind::Password) {
            f.kind = FieldKind::Text;
            f.value = Value::String(raw.trim().trim_matches('"').to_string());
        }
        match meta.and_then(|m| out.iter_mut().find(|s| s.id == m.1)) {
            Some(s) => s.fields.push(f),
            None => other.fields.push(f),
        }
    }
    out.push(other);
    out.retain(|s| !s.fields.is_empty());
    ConfigDoc { id: id.into(), label: label.into(), file_id: file_id.into(), sections: out, error: None }
}

/// Un campo de texto con opciones fijas (por ejemplo la dificultad).
#[allow(dead_code)]
pub fn enum_options(opts: &[(i64, &str)]) -> FieldKind {
    FieldKind::Enum { options: opts.iter().map(|(v, l)| EnumOption { value: *v, label: l.to_string() }).collect() }
}

// ---------- Palworld: OptionSettings=(A=1,B="x",C=(a,b)) ----------

/// Divide el interior de `OptionSettings=(...)` en `(clave, valor en bruto)` respetando comillas y paréntesis.
pub fn split_options(inner: &str) -> Vec<(String, String)> {
    let mut parts: Vec<String> = Vec::new();
    let (mut cur, mut depth, mut quoted) = (String::new(), 0i32, false);
    for c in inner.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                cur.push(c);
            }
            '(' if !quoted => {
                depth += 1;
                cur.push(c);
            }
            ')' if !quoted => {
                depth -= 1;
                cur.push(c);
            }
            ',' if !quoted && depth == 0 => parts.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    if !cur.trim().is_empty() {
        parts.push(cur);
    }
    parts
        .into_iter()
        .filter_map(|p| p.split_once('=').map(|(k, v)| (k.trim().to_string(), v.trim().to_string())))
        .collect()
}

/// Interior de `OptionSettings=( … )` y la posición de ese interior en el texto.
fn option_span(text: &str) -> Option<(usize, usize)> {
    let key = text.find("OptionSettings=(")?;
    let start = key + "OptionSettings=(".len();
    let (mut depth, mut quoted) = (1i32, false);
    for (i, c) in text[start..].char_indices() {
        match c {
            '"' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => {
                depth -= 1;
                if depth == 0 {
                    return Some((start, start + i));
                }
            }
            _ => {}
        }
    }
    None
}

pub fn read_options(text: &str) -> Vec<(String, String)> {
    option_span(text).map(|(a, b)| split_options(&text[a..b])).unwrap_or_default()
}

pub fn option_get(text: &str, key: &str) -> Option<String> {
    read_options(text).into_iter().find(|(k, _)| k == key).map(|(_, v)| v.trim_matches('"').to_string())
}

/// Escribe `changes` (clave → valor ya codificado) dejando el resto de opciones y del fichero como estaban.
pub fn write_options(text: &str, changes: &[(String, String)]) -> String {
    let mut pairs = read_options(text);
    for (k, v) in changes {
        match pairs.iter_mut().find(|(pk, _)| pk == k) {
            Some(p) => p.1 = v.clone(),
            None => pairs.push((k.clone(), v.clone())),
        }
    }
    let body = pairs.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(",");
    match option_span(text) {
        Some((a, b)) => format!("{}{}{}", &text[..a], body, &text[b..]),
        None => format!("[/Script/Pal.PalGameWorldSettings]\nOptionSettings=({body})\n"),
    }
}

/// Aplica los cambios del editor (`clave → valor JSON`) sobre el texto de Palworld.
pub fn apply_options(text: &str, changes: &HashMap<String, Value>) -> Result<String, String> {
    let cur = read_options(text);
    let mut enc: Vec<(String, String)> = Vec::new();
    let mut keys: Vec<&String> = changes.keys().collect();
    keys.sort();
    for k in keys {
        let old = cur.iter().find(|(pk, _)| pk == k).map(|(_, v)| v.as_str()).ok_or_else(|| format!("Ajuste desconocido: {k}"))?;
        let quote = old.trim().starts_with('"');
        enc.push((k.clone(), encode(old, &changes[k], quote)?));
    }
    Ok(write_options(text, &enc))
}

// ---------- 7 Days to Die: <property name="X" value="Y"/> ----------

/// Todas las propiedades `<property name=".." value=".."/>` en orden.
pub fn xml_props(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find("<property") {
        let tail = &rest[i..];
        let Some(end) = tail.find('>') else { break };
        let tag = &tail[..end];
        // Las líneas comentadas (`<!-- <property .../> -->`) no cuentan.
        let before = &rest[..i];
        let commented = before.rfind("<!--").is_some_and(|c| before[c..].find("-->").is_none());
        if !commented {
            if let (Some(n), Some(v)) = (attr(tag, "name"), attr(tag, "value")) {
                out.push((n, xml_unescape(&v)));
            }
        }
        rest = &tail[end..];
    }
    out
}

fn attr(tag: &str, name: &str) -> Option<String> {
    let pat = format!("{name}=\"");
    let i = tag.find(&pat)? + pat.len();
    let j = tag[i..].find('"')?;
    Some(tag[i..i + j].to_string())
}

pub fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

pub fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&")
}

pub fn xml_get(text: &str, name: &str) -> Option<String> {
    xml_props(text).into_iter().find(|(n, _)| n == name).map(|(_, v)| v)
}

/// Cambia el valor de la propiedad `name` (activa, no comentada) o la añade antes del cierre.
pub fn xml_set(text: &str, name: &str, value: &str) -> String {
    let needle = format!("name=\"{name}\"");
    let new_tag = |old: Option<&str>| {
        let _ = old;
        format!("<property name=\"{name}\" value=\"{}\" />", xml_escape(value))
    };
    let mut search = 0;
    while let Some(rel) = text[search..].find(&needle) {
        let pos = search + rel;
        let Some(open) = text[..pos].rfind("<property") else { break };
        let Some(close_rel) = text[pos..].find('>') else { break };
        let close = pos + close_rel + 1;
        let before = &text[..open];
        let commented = before.rfind("<!--").is_some_and(|c| before[c..].find("-->").is_none());
        // Que la etiqueta encontrada sea de verdad la de esta propiedad.
        if !commented && !text[open..pos].contains('>') {
            return format!("{}{}{}", &text[..open], new_tag(Some(&text[open..close])), &text[close..]);
        }
        search = pos + needle.len();
    }
    match text.rfind("</ServerSettings>") {
        Some(i) => format!("{}  {}\n{}", &text[..i], new_tag(None), &text[i..]),
        None => format!("{text}\n{}\n", new_tag(None)),
    }
}

/// Aplica los cambios del editor a un XML de 7 Days to Die.
pub fn apply_xml(text: &str, changes: &HashMap<String, Value>) -> Result<String, String> {
    let cur = xml_props(text);
    let mut out = text.to_string();
    let mut keys: Vec<&String> = changes.keys().collect();
    keys.sort();
    for k in keys {
        let old = cur.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str()).ok_or_else(|| format!("Ajuste desconocido: {k}"))?;
        let v = encode(old, &changes[k], false)?;
        out = xml_set(&out, k, &v);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const PAL: &str = "[/Script/Pal.PalGameWorldSettings]\nOptionSettings=(Difficulty=None,ExpRate=1.000000,ServerName=\"Mi, mundo\",CrossplayPlatforms=(Steam,Xbox),RCONEnabled=False,ServerPlayerMaxNum=32)\n";

    #[test]
    fn palworld_options_parse_and_edit() {
        let o = read_options(PAL);
        assert_eq!(o.len(), 6);
        assert_eq!(option_get(PAL, "ServerName").as_deref(), Some("Mi, mundo"));
        assert_eq!(option_get(PAL, "CrossplayPlatforms").as_deref(), Some("(Steam,Xbox)"));
        let ch = HashMap::from([
            ("RCONEnabled".to_string(), json!(true)),
            ("ServerPlayerMaxNum".to_string(), json!(16)),
            ("ServerName".to_string(), json!("Otro")),
            ("Difficulty".to_string(), json!("Hard")),
            ("ExpRate".to_string(), json!(2.5)),
        ]);
        let t = apply_options(PAL, &ch).unwrap();
        assert!(t.contains("RCONEnabled=True") && t.contains("ServerPlayerMaxNum=16") && t.contains("ServerName=\"Otro\""));
        assert!(t.contains("Difficulty=Hard") && t.contains("ExpRate=2.5") && t.contains("CrossplayPlatforms=(Steam,Xbox)"));
        assert!(apply_options(PAL, &HashMap::from([("Nope".to_string(), json!(1))])).is_err());
        // Sin fichero previo se crea la sección.
        assert!(write_options("", &[("A".into(), "1".into())]).contains("OptionSettings=(A=1)"));
    }

    const XML: &str = "<?xml version=\"1.0\"?>\n<ServerSettings>\n  <property name=\"ServerName\" value=\"My &amp; Game\"/>\n  <!-- <property name=\"ServerPort\" value=\"1\"/> -->\n  <property name=\"ServerPort\"    value=\"26900\" />\n  <property name=\"EACEnabled\" value=\"true\"/>\n</ServerSettings>\n";

    #[test]
    fn xml_props_read_and_write() {
        assert_eq!(xml_get(XML, "ServerName").as_deref(), Some("My & Game"));
        assert_eq!(xml_get(XML, "ServerPort").as_deref(), Some("26900"));
        let t = xml_set(XML, "ServerPort", "26910");
        assert!(t.contains("value=\"26910\"") && t.contains("<!-- <property name=\"ServerPort\" value=\"1\"/> -->"));
        let t = xml_set(&t, "TelnetPort", "8090");
        assert_eq!(xml_get(&t, "TelnetPort").as_deref(), Some("8090"));
        assert!(t.trim_end().ends_with("</ServerSettings>"));
        let t = apply_xml(XML, &HashMap::from([("ServerName".to_string(), json!("A \"b\""))])).unwrap();
        assert_eq!(xml_get(&t, "ServerName").as_deref(), Some("A \"b\""));
        let t = apply_xml(XML, &HashMap::from([("EACEnabled".to_string(), json!(false))])).unwrap();
        assert_eq!(xml_get(&t, "EACEnabled").as_deref(), Some("false"));
    }

    #[test]
    fn fields_guess_kinds() {
        assert!(matches!(field_for("A", "True", "", "").kind, FieldKind::Bool));
        assert!(matches!(field_for("A", "12", "", "").kind, FieldKind::Int { .. }));
        assert!(matches!(field_for("A", "1.5", "", "").kind, FieldKind::Float { .. }));
        assert!(matches!(field_for("AdminPassword", "\"x\"", "", "").kind, FieldKind::Password));
        assert!(matches!(field_for("A", "\"x\"", "", "").kind, FieldKind::Text));
    }
}
