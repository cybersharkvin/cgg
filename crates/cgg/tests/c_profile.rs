use std::{collections::BTreeSet, fs, path::Path};

use assert_cmd::cargo::cargo_bin_cmd;
use serde_json::Value;
use tempfile::tempdir;

#[test]
fn per_file_profile_never_applies_to_a_same_named_neighbor() {
    let src = tempdir().unwrap();
    let scratch = tempdir().unwrap();
    for unit in ["left", "right"] {
        let dir = src.path().join(unit);
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("run.c"),
            format!(
                r#"
struct S {{ void (*run)(void); }};
static void target(void) {{}}
static const struct S table = {{ target }};
void {unit}(const struct S *s) {{
#ifdef FEATURE
    s->run();
#endif
}}
"#
            ),
        )
        .unwrap();
    }
    let profile = scratch.path().join("profile.json");
    let run = |profile: Option<&Path>| -> BTreeSet<String> {
        let mut cmd = cargo_bin_cmd!("cgg");
        cmd.arg(src.path()).args([
            "--indirect-calls",
            "--include-external",
            "-t",
            "json",
        ]);
        if let Some(p) = profile {
            cmd.arg("--c-profile").arg(p);
        }
        let output = cmd.assert().success();
        let g: Value = serde_json::from_slice(&output.get_output().stdout).unwrap();
        g["edges"]
            .as_array()
            .unwrap()
            .iter()
            // Count every edge from the source site. A disabled dispatch
            // must not turn into a guessed external or same-name direct call.
            .filter(|e| e["site_line"] == 7)
            .map(|e| {
                assert_eq!(e["resolver"], "dispatch:field-store");
                assert_eq!(
                    g["callables"][e["dst"].as_str().unwrap()]["simple_name"],
                    "target"
                );
                g["callables"][e["src"].as_str().unwrap()]["simple_name"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect()
    };
    let both = BTreeSet::from(["left".to_owned(), "right".to_owned()]);
    assert_eq!(run(None), both);
    fs::write(&profile, r#"{"units":{"left/run.c":{"FEATURE":null}}}"#).unwrap();
    assert_eq!(run(Some(&profile)), BTreeSet::from(["right".to_owned()]));
    fs::write(&profile, r#"{"units":{"left/run.c":{"FEATURE":0}}}"#).unwrap();
    assert_eq!(run(Some(&profile)), both);
}

#[test]
fn ambiguous_or_unmatched_profile_is_rejected() {
    let tmp = tempdir().unwrap();
    let src = tmp.path().join("unit.c");
    let profile = tmp.path().join("config.json");
    fs::write(&src, "void f(void) {}\n").unwrap();
    for (json, error) in [
        (
            r#"{"units":{"unit.c":{"USE":1,"USE":null}}}"#,
            "duplicate key",
        ),
        (r#"{"units":{"unit.c":{},"unit.c":{}}}"#, "duplicate key"),
        (r#"{"units":{"other/unit.c":{}}}"#, "does not match"),
        (r#"{"units":{"../unit.c":{}}}"#, "root-relative"),
        (
            r#"{"units":{"unit.c":{"1BAD":0}}}"#,
            "invalid --c-profile macro",
        ),
    ] {
        fs::write(&profile, json).unwrap();
        cargo_bin_cmd!("cgg")
            .arg(&src)
            .arg("--indirect-calls")
            .arg("--c-profile")
            .arg(&profile)
            .assert()
            .failure()
            .stderr(predicates::str::contains(error));
    }
    cargo_bin_cmd!("cgg")
        .arg(&src)
        .arg("--c-profile")
        .arg(&profile)
        .assert()
        .failure()
        .stderr(predicates::str::contains("requires --indirect-calls"));
}
