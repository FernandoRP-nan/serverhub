//! Interpreta los comentarios que el juego escribe sobre cada ajuste:
//! descripción, «Mínimo=… Máximo=… Por defecto=…» (español o inglés) y listas `1 = Opción`.

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Parsed {
    pub desc: String,
    pub min: Option<String>,
    pub max: Option<String>,
    pub default: Option<String>,
    pub options: Vec<(i64, String)>,
}

const MIN_KEYS: [&str; 4] = ["Mínimo=", "Minimum=", "mínimo=", "minimum="];
const MAX_KEYS: [&str; 4] = ["Máximo=", "Maximum=", "máximo=", "maximum="];
const DEF_KEYS: [&str; 6] = ["Por defecto=", "Default=", "por defecto=", "default=", "Por defecto =", "Predeterminado="];

fn find_any(text: &str, keys: &[&str]) -> Option<(usize, usize)> {
    keys.iter().filter_map(|k| text.find(k).map(|i| (i, i + k.len()))).min_by_key(|p| p.0)
}

fn number_token(s: &str) -> Option<String> {
    let t: String = s
        .trim_start()
        .chars()
        .enumerate()
        .take_while(|(i, c)| c.is_ascii_digit() || *c == '.' || ((*c == '-' || *c == '+') && *i == 0))
        .map(|(_, c)| c)
        .collect();
    let t = t.trim_end_matches('.').to_string();
    (!t.is_empty() && t != "-" && t != "+").then_some(t)
}

/// `N = texto` (línea de enumeración).
fn enum_line(l: &str) -> Option<(i64, String)> {
    let (n, rest) = l.split_once('=')?;
    let n = n.trim().parse::<i64>().ok()?;
    Some((n, rest.trim().to_string()))
}

pub fn parse(lines: &[String]) -> Parsed {
    let mut options = Vec::new();
    let mut text_lines: Vec<&str> = Vec::new();
    for l in lines {
        match enum_line(l) {
            Some(o) => options.push(o),
            None => text_lines.push(l.trim()),
        }
    }
    let text = text_lines.iter().filter(|l| !l.is_empty()).cloned().collect::<Vec<_>>().join(" ");
    let mn = find_any(&text, &MIN_KEYS);
    let mx = find_any(&text, &MAX_KEYS);
    let df = find_any(&text, &DEF_KEYS);
    let min = mn.and_then(|(_, e)| number_token(&text[e..]));
    let max = mx.and_then(|(_, e)| number_token(&text[e..]));
    let default = df.map(|(_, e)| text[e..].trim().to_string()).filter(|s| !s.is_empty());
    let cut = [mn, mx, df].iter().flatten().map(|p| p.0).min().unwrap_or(text.len());
    let desc = text[..cut].trim().to_string();
    let mut p = Parsed { desc, min, max, default, options };
    if p.options.is_empty() {
        p.options = inline_options(&p.desc, p.min.as_deref(), p.max.as_deref());
    }
    p
}

/// Enumeraciones escritas en la propia frase: «1=Oculto 2=Amigos 3=Todos» o «1 - banear, 2 - expulsar».
fn inline_options(desc: &str, min: Option<&str>, max: Option<&str>) -> Vec<(i64, String)> {
    for sep in ["=", " - "] {
        let first: i64 = min.and_then(|m| m.parse().ok()).unwrap_or(1);
        let mut marks: Vec<(i64, usize, usize)> = Vec::new(); // (n, inicio marca, fin marca)
        let mut from = 0usize;
        let mut k = first;
        loop {
            let pat = format!("{k}{sep}");
            let Some(rel) = desc[from..].find(&pat) else { break };
            let at = from + rel;
            let ok_before = at == 0 || desc[..at].ends_with(|c: char| c.is_whitespace() || c == ':' || c == '(' || c == ',');
            if !ok_before {
                from = at + pat.len();
                continue;
            }
            marks.push((k, at, at + pat.len()));
            from = at + pat.len();
            k += 1;
        }
        if marks.len() < 2 || marks[0].0 != first {
            continue;
        }
        let last = marks.last().unwrap().0;
        if let Some(m) = max.and_then(|m| m.parse::<i64>().ok()) {
            if m != last {
                continue;
            }
        }
        let mut out = Vec::new();
        for (i, (n, _, end)) in marks.iter().enumerate() {
            let stop = marks.get(i + 1).map(|m| m.1).unwrap_or(desc.len());
            let label = desc[*end..stop].trim().trim_end_matches([',', ';', '.']).trim().to_string();
            if label.is_empty() {
                out.clear();
                break;
            }
            out.push((*n, label));
        }
        if out.len() >= 2 {
            return out;
        }
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn l(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn range_es_and_en() {
        let p = parse(&l(&["Puerto. Mínimo=0 Máximo=65535 Por defecto=16261"]));
        assert_eq!((p.desc.as_str(), p.min.as_deref(), p.max.as_deref(), p.default.as_deref()), ("Puerto.", Some("0"), Some("65535"), Some("16261")));
        let p = parse(&l(&["Port. Minimum=0.50 Maximum=2.00 Default=1.00"]));
        assert_eq!((p.min.as_deref(), p.max.as_deref(), p.default.as_deref()), (Some("0.50"), Some("2.00"), Some("1.00")));
        let p = parse(&l(&["Mínimo=-1 Máximo=100 Por defecto=25"]));
        assert_eq!((p.desc.as_str(), p.min.as_deref()), ("", Some("-1")));
    }

    #[test]
    fn enum_lines_and_default_label() {
        let p = parse(&l(&["Velocidad. Por defecto=Tambaleantes veloces", "1 = Corredores", "2 = Tambaleantes veloces"]));
        assert_eq!(p.options, vec![(1, "Corredores".into()), (2, "Tambaleantes veloces".into())]);
        assert_eq!(p.default.as_deref(), Some("Tambaleantes veloces"));
        assert_eq!(p.desc, "Velocidad.");
    }

    #[test]
    fn inline_enums() {
        let p = parse(&l(&["Qué hacer: 1 - banear, 2 - expulsar, 3 - registrar, 4 - silenciar"]));
        assert_eq!(p.options.len(), 4);
        assert_eq!(p.options[3], (4, "silenciar".into()));
        let p = parse(&l(&["Visibilidad. 1=Oculto 2=Amigos 3=Todos Mínimo=1 Máximo=4 Por defecto=1"]));
        assert!(p.options.is_empty(), "incompleto respecto al máximo");
        let p = parse(&l(&["Visibilidad. 1=Oculto 2=Amigos 3=Todos Mínimo=1 Máximo=3 Por defecto=1"]));
        assert_eq!(p.options.len(), 3);
    }
}
