use super::*;
use serde_json::json;

const INI: &str = include_str!("../../fixtures/servertest.ini");
const LUA: &str = include_str!("../../fixtures/servertest_SandboxVars.lua");

fn field<'a>(d: &'a ConfigDoc, path: &str) -> &'a Field {
    d.sections.iter().flat_map(|s| &s.fields).find(|f| f.path == path).unwrap_or_else(|| panic!("falta {path}"))
}
fn ch(pairs: &[(&str, Value)]) -> HashMap<String, Value> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
}

#[test]
fn ini_schema_from_fixture() {
    let d = build_ini_doc("server", "Servidor", "ini", INI);
    let total: usize = d.sections.iter().map(|s| s.fields.len()).sum();
    assert!(total > 140, "{total}");
    let other = d.sections.iter().find(|s| s.id == "other").map(|s| s.fields.len()).unwrap_or(0);
    assert_eq!(other, 0, "claves sin categoría en INI");
    let f = field(&d, "MaxPlayers");
    assert_eq!(f.label, "Jugadores máximos");
    assert_eq!(f.kind, FieldKind::Int { min: Some(1.0), max: Some(254.0), step: 1.0 });
    assert_eq!(f.default, Some(json!(32)));
    assert!(!f.description.contains("Mínimo"));
    assert_eq!(field(&d, "PVP").kind, FieldKind::Bool);
    assert!(matches!(field(&d, "VoiceMinDistance").kind, FieldKind::Float { .. }));
    assert!(matches!(field(&d, "SpeedLimit").kind, FieldKind::Float { min: Some(m), max: Some(_), step } if m == 10.0 && (step - 0.01).abs() < 1e-12));
    assert!(matches!(field(&d, "Password").kind, FieldKind::Password));
    assert!(field(&d, "RCONPassword").secret && field(&d, "DiscordToken").secret && field(&d, "WebhookAddress").secret);
    assert_eq!(field(&d, "Mods").kind, FieldKind::List { separator: ";".into() });
    assert_eq!(field(&d, "Map").value, json!("Muldraugh, KY"));
    assert_eq!(field(&d, "PublicName").kind, FieldKind::Text);
    // sin comentario: etiqueta curada
    assert_eq!(field(&d, "ChatStreams").label, "Canales de chat");
    assert_eq!(d.sections[0].id, "general");
}

#[test]
fn lua_schema_from_fixture() {
    let d = build_lua_doc("world", "Mundo", "sandbox", LUA);
    assert!(d.error.is_none());
    let total: usize = d.sections.iter().map(|s| s.fields.len()).sum();
    assert!(total > 180, "{total}");
    let other = d.sections.iter().find(|s| s.id == "other").map(|s| s.fields.len()).unwrap_or(0);
    assert_eq!(other, 0, "claves sin categoría en Lua");
    assert!(d.sections.iter().all(|s| s.fields.iter().all(|f| f.path != "VERSION")));
    let z = field(&d, "Zombies");
    match &z.kind {
        FieldKind::Enum { options } => {
            assert_eq!(options.len(), 6);
            assert_eq!(options[0], EnumOption { value: 1, label: "Zombicidio".into() });
        }
        k => panic!("{k:?}"),
    }
    assert_eq!(z.value, json!(4));
    assert_eq!(z.default, Some(json!(4)), "Por defecto=Normal -> 4");
    assert_eq!(field(&d, "DayLength").default, Some(json!(4)), "etiqueta con coma");
    let s = field(&d, "ZombieLore.Speed");
    assert_eq!(s.label, "Velocidad");
    assert_eq!(s.default, Some(json!(4)));
    assert_eq!(field(&d, "FoodLootNew").kind, FieldKind::Float { min: Some(0.0), max: Some(4.0), step: 0.01 });
    assert_eq!(field(&d, "FoodLootNew").default, Some(json!(0.8)));
    assert_eq!(field(&d, "ZombieConfig.PopulationPeakDay").kind, FieldKind::Int { min: Some(1.0), max: Some(365.0), step: 1.0 });
    assert_eq!(field(&d, "ZombieVoronoiNoise").kind, FieldKind::Bool);
    assert_eq!(field(&d, "WorldItemRemovalList").kind, FieldKind::List { separator: ", ".into() });
    let ids: Vec<_> = d.sections.iter().map(|s| s.id.as_str()).collect();
    assert!(ids.contains(&"lore") && ids.contains(&"zconf") && ids.contains(&"xp"));
}

#[test]
fn round_trip_is_byte_identical() {
    // Cambiar cada campo a su propio valor no altera nada (ni siquiera con otro formato numérico).
    let d = build_ini_doc("s", "s", "ini", INI);
    let all: HashMap<String, Value> = d.sections.iter().flat_map(|s| &s.fields).map(|f| (f.path.clone(), f.value.clone())).collect();
    assert_eq!(apply_changes(Fmt::Ini, INI, &all).unwrap(), INI);
    let d = build_lua_doc("w", "w", "sandbox", LUA);
    let all: HashMap<String, Value> = d.sections.iter().flat_map(|s| &s.fields).map(|f| (f.path.clone(), f.value.clone())).collect();
    assert_eq!(apply_changes(Fmt::Lua, LUA, &all).unwrap(), LUA);
    assert_eq!(apply_changes(Fmt::Lua, LUA, &HashMap::new()).unwrap(), LUA);
    // CRLF
    let crlf = INI.replace('\n', "\r\n");
    let all: HashMap<String, Value> = build_ini_doc("s", "s", "ini", &crlf).sections.iter().flat_map(|s| &s.fields).map(|f| (f.path.clone(), f.value.clone())).collect();
    assert_eq!(apply_changes(Fmt::Ini, &crlf, &all).unwrap(), crlf);
}

#[test]
fn edits_only_the_value() {
    let out = apply_changes(Fmt::Lua, LUA, &ch(&[("ZombieLore.Speed", json!(1)), ("Zombies", json!(2)), ("FoodLootNew", json!(1.5)), ("WorldItemRemovalList", json!("Base.A, Base.B"))])).unwrap();
    assert!(out.contains("        Speed = 1,\n"));
    assert!(out.contains("    Zombies = 2,\n"));
    assert!(out.contains("    FoodLootNew = 1.5,\n"));
    assert!(out.contains("    WorldItemRemovalList = \"Base.A, Base.B\",\n"));
    assert_eq!(out.lines().count(), LUA.lines().count());
    let diff = out.lines().zip(LUA.lines()).filter(|(a, b)| a != b).count();
    assert_eq!(diff, 4);
    // y los demás ZombieLore/MultiplierConfig.Strength siguen intactos
    let d = build_lua_doc("w", "w", "s", &out);
    assert_eq!(field(&d, "ZombieLore.Speed").value, json!(1));
    assert_eq!(field(&d, "MultiplierConfig.Strength").value, json!(1.0));
    // un float entero se escribe con decimal
    let out = apply_changes(Fmt::Lua, LUA, &ch(&[("FoodLootNew", json!(2))])).unwrap();
    assert!(out.contains("    FoodLootNew = 2.0,\n"));

    let out = apply_changes(Fmt::Ini, INI, &ch(&[("PVP", json!(true)), ("MaxPlayers", json!(10)), ("Password", json!("abc def")), ("Mods", json!("a;b"))])).unwrap();
    assert!(out.contains("\nPVP=true\n") && out.contains("\nMaxPlayers=10\n") && out.contains("\nPassword=abc def\n") && out.contains("\nMods=a;b\n"));
    assert_eq!(out.lines().count(), INI.lines().count());
    let back = apply_changes(Fmt::Ini, &out, &ch(&[("PVP", json!(false)), ("MaxPlayers", json!(32)), ("Password", json!("")), ("Mods", json!(""))])).unwrap();
    assert_eq!(back, INI);
}

#[test]
fn validation_errors() {
    let e = |fmt, t: &str, k: &str, v: Value| apply_changes(fmt, t, &ch(&[(k, v)])).unwrap_err();
    assert!(e(Fmt::Ini, INI, "MaxPlayers", json!(300)).contains("entre 1 y 254"));
    assert!(e(Fmt::Ini, INI, "MaxPlayers", json!(2.5)).contains("entero"));
    assert!(e(Fmt::Ini, INI, "MaxPlayers", json!("x")).contains("número"));
    assert!(e(Fmt::Ini, INI, "PVP", json!(3)).contains("sí o no"));
    assert!(e(Fmt::Ini, INI, "PublicName", json!("a\nb")).contains("saltos"));
    assert!(e(Fmt::Ini, INI, "NoExiste", json!(1)).contains("desconocido"));
    assert!(e(Fmt::Lua, LUA, "Zombies", json!(9)).contains("opción"));
    assert!(e(Fmt::Lua, LUA, "FoodLootNew", json!(5.0)).contains("entre 0 y 4"));
    assert!(e(Fmt::Lua, LUA, "ZombieLore", json!(1)).contains("desconocido"));
}

#[test]
fn english_comments_and_strings() {
    let ini = "# Max players. Minimum=1 Maximum=100 Default=16\nMaxPlayers=16\n# Rate. Minimum=0.50 Maximum=2.00 Default=1.00\nRate=1.0\n";
    let d = build_ini_doc("s", "s", "ini", ini);
    assert_eq!(field(&d, "MaxPlayers").kind, FieldKind::Int { min: Some(1.0), max: Some(100.0), step: 1.0 });
    assert_eq!(field(&d, "MaxPlayers").default, Some(json!(16)));
    assert_eq!(field(&d, "Rate").default, Some(json!(1.0)));
    assert_eq!(field(&d, "Rate").label, "Rate");
    assert_eq!(field(&d, "MaxPlayers").label, "Jugadores máximos");
    let lua = "SandboxVars = {\n    -- How fast. Default=Normal\n    -- 1 = Fast\n    -- 2 = Normal\n    Speed = 2,\n    Name = \"a \\\"b\\\"\",\n}\n";
    let d = build_lua_doc("w", "w", "s", lua);
    assert_eq!(field(&d, "Speed").default, Some(json!(2)));
    assert_eq!(field(&d, "Name").value, json!("a \"b\""));
    assert_eq!(field(&d, "Speed").label, "How fast");
    let out = apply_changes(Fmt::Lua, lua, &ch(&[("Name", json!("x\\y"))])).unwrap();
    assert!(out.contains("Name = \"x\\\\y\","));
}

#[test]
fn broken_lua_reports_error() {
    let d = build_lua_doc("w", "w", "s", "SandboxVars = { A = ");
    assert!(d.error.is_some() && d.sections.is_empty());
}

/// Comprobación contra los ficheros reales (solo lectura):
/// `SERVERHUB_REAL_DIR=~/Zomboid/Server cargo test real_files -- --ignored --nocapture`
#[test]
#[ignore]
fn real_files_report() {
    let dir = std::env::var("SERVERHUB_REAL_DIR").expect("SERVERHUB_REAL_DIR");
    for (id, file, fmt) in [("server", "servertest.ini", Fmt::Ini), ("world", "servertest_SandboxVars.lua", Fmt::Lua)] {
        let text = std::fs::read_to_string(std::path::Path::new(&dir).join(file)).unwrap();
        let d = if fmt == Fmt::Ini { build_ini_doc(id, id, file, &text) } else { build_lua_doc(id, id, file, &text) };
        assert!(d.error.is_none(), "{:?}", d.error);
        let total: usize = d.sections.iter().map(|s| s.fields.len()).sum();
        let other: Vec<&str> = d.sections.iter().filter(|s| s.id == "other").flat_map(|s| s.fields.iter().map(|f| f.path.as_str())).collect();
        println!("{file}: {total} campos, {} secciones, Otros={} {:?}", d.sections.len(), other.len(), other);
        for s in &d.sections {
            println!("  {} ({})", s.label, s.fields.len());
        }
        let kinds = |p: fn(&FieldKind) -> bool| d.sections.iter().flat_map(|s| &s.fields).filter(|f| p(&f.kind)).count();
        println!("  bool={} int={} float={} enum={} text={} pass={} list={}",
            kinds(|k| matches!(k, FieldKind::Bool)), kinds(|k| matches!(k, FieldKind::Int { .. })), kinds(|k| matches!(k, FieldKind::Float { .. })),
            kinds(|k| matches!(k, FieldKind::Enum { .. })), kinds(|k| matches!(k, FieldKind::Text)), kinds(|k| matches!(k, FieldKind::Password)), kinds(|k| matches!(k, FieldKind::List { .. })));
        let nodef = d.sections.iter().flat_map(|s| &s.fields).filter(|f| f.default.is_none() && !f.secret).count();
        println!("  sin valor por defecto: {nodef}");
        let all: HashMap<String, Value> = d.sections.iter().flat_map(|s| &s.fields).map(|f| (f.path.clone(), f.value.clone())).collect();
        assert_eq!(apply_changes(fmt, &text, &all).unwrap(), text, "round-trip {file}");
    }
}
