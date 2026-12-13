use std::{collections::BTreeSet, fs};

use assert_cmd::cargo::cargo_bin_cmd;
use serde_json::Value;
use tempfile::tempdir;

fn run(dir: &std::path::Path, profile: &str) -> Value {
    let output = cargo_bin_cmd!("cgg")
        .arg(dir)
        .arg("--indirect-calls")
        .arg("--c-profile")
        .arg(dir.join(profile))
        .args(["-t", "json"])
        .assert()
        .success();
    serde_json::from_slice(&output.get_output().stdout).unwrap()
}

fn targets(g: &Value, caller: &str) -> BTreeSet<(String, u64)> {
    g["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| {
            let src = &g["callables"][e["src"].as_str()?];
            if src["simple_name"] != caller {
                return None;
            }
            Some((
                g["callables"][e["dst"].as_str()?]["simple_name"]
                    .as_str()
                    .unwrap_or("")
                    .to_string(),
                e["site_line"].as_u64().unwrap(),
            ))
        })
        .collect()
}

#[test]
fn the_active_arm_of_a_configuration_chooses_the_alias_target() {
    let dir = tempdir().unwrap();
    let put = |name: &str, text: &str| fs::write(dir.path().join(name), text).unwrap();
    put(
        "conv.c",
        "#ifdef UTF16\n#define CONV Conv16\n#else\n#define CONV Conv8\n#endif\nvoid Conv8(void);\nvoid Conv16(void);\nvoid f(void) { CONV(); }\n",
    );
    put("utf8.json", r#"{"units":{"conv.c":{"UTF16":null}}}"#);
    put("utf16.json", r#"{"units":{"conv.c":{"UTF16":1}}}"#);
    assert_eq!(
        targets(&run(dir.path(), "utf8.json"), "f"),
        BTreeSet::from([("Conv8".into(), 8)])
    );
    assert_eq!(
        targets(&run(dir.path(), "utf16.json"), "f"),
        BTreeSet::from([("Conv16".into(), 8)])
    );
}

#[test]
fn an_alias_reaches_the_generated_template_instance_it_names() {
    let dir = tempdir().unwrap();
    let put = |name: &str, text: &str| fs::write(dir.path().join(name), text).unwrap();
    put("decl.h", "void Get8(void);\nvoid Get16(void);\n");
    put(
        "template.inc.c",
        "#ifdef BUILD\nvoid NS(Get8)(void) { }\nvoid NS(Get16)(void) { }\n#endif\n",
    );
    put(
        "use.c",
        "#include \"decl.h\"\n#define NS(x) x\n#define BUILD\n#include \"template.inc.c\"\n#ifdef UTF16\n#define GET Get16\n#else\n#define GET Get8\n#endif\nvoid use(void) { GET(); }\n",
    );
    put("utf8.json", r#"{"units":{"use.c":{"UTF16":null}}}"#);
    put("utf16.json", r#"{"units":{"use.c":{"UTF16":1}}}"#);
    let g = run(dir.path(), "utf8.json");
    let dst = g["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| g["callables"][e["src"].as_str().unwrap()]["simple_name"] == "use")
        .map(|e| &g["callables"][e["dst"].as_str().unwrap()])
        .unwrap();
    assert_eq!(dst["simple_name"], "Get8");
    assert_eq!(dst["synthetic"], true);
    let dst = g["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["resolver"] == "alias:macro")
        .map(|e| &g["callables"][e["dst"].as_str().unwrap()])
        .collect::<Vec<_>>();
    assert_eq!(dst.len(), 1);
}

#[test]
fn an_undecidable_or_non_identifier_alias_abstains() {
    let dir = tempdir().unwrap();
    let put = |name: &str, text: &str| fs::write(dir.path().join(name), text).unwrap();
    put(
        "f.c",
        "#ifdef MAYBE\n#define A one\n#else\n#define A two\n#endif\n#define B (one)\n#define C one\n#undef C\nvoid one(void);\nvoid two(void);\nvoid f(void) { A(); B(); C(); }\n",
    );
    put("p.json", r#"{"units":{"f.c":{}}}"#);
    assert!(targets(&run(dir.path(), "p.json"), "f").is_empty());
}

#[test]
fn a_function_like_macro_named_by_an_alias_keeps_its_actuals() {
    let dir = tempdir().unwrap();
    let put = |name: &str, text: &str| fs::write(dir.path().join(name), text).unwrap();
    put(
        "conv.h",
        "typedef struct { const char *(*toUtf8)(void); } S;\n#define XmlConvert(p) ((p)->toUtf8())\n",
    );
    put(
        "f.c",
        "#include \"conv.h\"\n#define CV XmlConvert\nstatic const char *handler(void);\nconst char *run(void) { S s; s.toUtf8 = handler; CV(&s); return 0; }\n",
    );
    put("p.json", r#"{"units":{"f.c":{}}}"#);
    let g = run(dir.path(), "p.json");
    assert_eq!(
        targets(&g, "run"),
        BTreeSet::from([("XmlConvert".into(), 4), ("handler".into(), 4),])
    );
}

#[test]
fn aliases_need_an_unshadowed_declaration_at_the_site() {
    let dir = tempdir().unwrap();
    let put = |name: &str, text: &str| fs::write(dir.path().join(name), text).unwrap();
    put("decoy.h", "void hidden(void);\n");
    put("rewrite.h", "#undef MID\n#define MID another\n");
    put(
        "impl.c",
        "void after(void) {}\nstatic void local(void) {}\nvoid hidden(void) {}\n",
    );
    put("decoy.py", "def local(): pass\n");
    put(
        "caller.c",
        "#include \"missing/decoy.h\"\n#define H hidden\n#define L late\n#define M MID\n#define MID hidden\n#include \"rewrite.h\"\n#define S local\nstatic inline void local(void) {}\nvoid run(void) { H(); L(); M(); S(); }\nvoid late(void) {}\n",
    );
    put("profile.json", r#"{"units":{"caller.c":{}}}"#);
    let g = run(dir.path(), "profile.json");
    assert_eq!(targets(&g, "run"), BTreeSet::from([("local".into(), 9)]));
    let dst = g["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["resolver"] == "alias:macro")
        .unwrap()["dst"]
        .as_str()
        .unwrap();
    assert_eq!(
        g["callables"][dst]["file"],
        g["callables"]
            .as_object()
            .unwrap()
            .values()
            .find(|n| n["simple_name"] == "run")
            .unwrap()["file"]
    );
}
