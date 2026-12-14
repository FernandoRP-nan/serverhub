//! Edición de ficheros .ini simple (clave=valor) conservando comentarios,
//! orden y claves desconocidas.

fn line_key(line: &str) -> Option<(&str, &str)> {
    let t = line.trim_start();
    if t.is_empty() || t.starts_with('#') || t.starts_with(';') || t.starts_with('[') {
        return None;
    }
    let (k, v) = t.split_once('=')?;
    Some((k.trim(), v))
}

pub fn get(content: &str, key: &str) -> Option<String> {
    content.lines().find_map(|l| {
        let (k, v) = line_key(l)?;
        (k == key).then(|| v.trim_end_matches('\r').trim().to_string())
    })
}

/// Cambia el valor de `key` (primera aparición) o la añade al final.
pub fn set(content: &str, key: &str, value: &str) -> String {
    let mut out = String::with_capacity(content.len() + key.len() + value.len() + 2);
    let mut done = false;
    for line in content.split_inclusive('\n') {
        if !done {
            if let Some((k, _)) = line_key(line) {
                if k == key {
                    let ending = if line.ends_with("\r\n") {
                        "\r\n"
                    } else if line.ends_with('\n') {
                        "\n"
                    } else {
                        ""
                    };
                    out.push_str(&format!("{key}={value}{ending}"));
                    done = true;
                    continue;
                }
            }
        }
        out.push_str(line);
    }
    if !done {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&format!("{key}={value}\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# comentario\nPVP=true\n; otro\nMods=a;b\nCustomKey = x y\r\nPublicName=My Server\n";

    #[test]
    fn get_values() {
        assert_eq!(get(SAMPLE, "PVP").as_deref(), Some("true"));
        assert_eq!(get(SAMPLE, "CustomKey").as_deref(), Some("x y"));
        assert_eq!(get(SAMPLE, "Nope"), None);
        assert_eq!(get(SAMPLE, "Mods").as_deref(), Some("a;b"));
    }

    #[test]
    fn round_trip_unchanged() {
        let v = get(SAMPLE, "PVP").unwrap();
        assert_eq!(set(SAMPLE, "PVP", &v), SAMPLE);
    }

    #[test]
    fn preserves_comments_order_unknown() {
        let out = set(SAMPLE, "PVP", "false");
        assert_eq!(
            out,
            "# comentario\nPVP=false\n; otro\nMods=a;b\nCustomKey = x y\r\nPublicName=My Server\n"
        );
        let out = set(&out, "CustomKey", "z");
        assert!(out.contains("CustomKey=z\r\n"));
    }

    #[test]
    fn appends_missing_key() {
        let out = set("A=1", "B", "2");
        assert_eq!(out, "A=1\nB=2\n");
        assert_eq!(set("", "B", "2"), "B=2\n");
    }
}
