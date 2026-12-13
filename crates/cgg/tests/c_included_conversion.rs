use std::{collections::BTreeSet, fs};

use assert_cmd::cargo::cargo_bin_cmd;
use serde_json::Value;
use tempfile::tempdir;

#[test]
fn a_conversion_in_a_pointer_returning_template_uses_its_own_includer() {
    let dir = tempdir().unwrap();
    let put = |name: &str, text: &str| fs::write(dir.path().join(name), text).unwrap();
    put(
        "table.h",
        "typedef struct S { int (*first)(int); int (*second)(int); } S;\n",
    );
    for (name, member) in [("one", "first"), ("two", "second")] {
        put(
            &format!("{name}.h"),
            &format!("#include \"table.h\"\n#define CONV(p,n) ((p)->{member}(n))\n"),
        );
        let builder = if name == "one" { "x" } else { "x##Two" };
        put(
            &format!("{name}.c"),
            &format!(
                "#include \"{name}.h\"\n#define NAME(x) {builder}\n#define BUILD\n#include \"template.inc.c\"\n"
            ),
        );
    }
    put(
        "disabled.c",
        "#include \"one.h\"\n#define NAME(x) x##Off\n#define BUILD\n#ifdef OFF\n#include \"template.inc.c\"\n#endif\n",
    );
    put(
        "tables.c",
        "#include \"table.h\"\nstatic int a(int n) {return n+1;}\nstatic int b(int n) {return n+2;}\nstatic const S table = {a,b};\n",
    );
    put(
        "template.inc.c",
        "#ifdef BUILD\nstatic const S *NAME(convert)(const S *p) {\n CONV(p,0);\n#ifdef MAYBE\n CONV(p,0);\n#endif\n return p;\n}\n#endif\n",
    );
    let profile = dir.path().join("profile.json");
    put(
        "profile.json",
        r#"{"units":{"one.c":{},"two.c":{},"disabled.c":{"OFF":null},"template.inc.c":{}}}"#,
    );
    let output = cargo_bin_cmd!("cgg")
        .arg(dir.path())
        .arg("--indirect-calls")
        .arg("--c-profile")
        .arg(profile)
        .args(["-t", "json"])
        .assert()
        .success();
    let g: Value = serde_json::from_slice(&output.get_output().stdout).unwrap();
    assert!(
        !g["callables"]
            .as_object()
            .unwrap()
            .values()
            .any(|n| n["simple_name"] == "convertOff")
    );
    let pairs: BTreeSet<_> = g["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| {
            let src = &g["callables"][e["src"].as_str()?];
            let name = src["simple_name"].as_str()?;
            if !matches!(name, "convert" | "convertTwo")
                || e["resolver"] != "dispatch:field-store"
            {
                return None;
            }
            Some((
                name,
                g["callables"][e["dst"].as_str()?]["simple_name"].as_str()?,
                e["site_line"].as_u64()?,
            ))
        })
        .collect();
    assert_eq!(
        pairs,
        BTreeSet::from([("convert", "a", 3), ("convertTwo", "b", 3)])
    );
}
