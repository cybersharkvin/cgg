use std::{collections::BTreeSet, fs, path::Path};

use assert_cmd::cargo::cargo_bin_cmd;
use serde_json::Value;
use tempfile::TempDir;

fn graph(src: &Path, out: &Path, args: &[&str]) -> Value {
    cargo_bin_cmd!("cgg")
        .current_dir(src)
        .args([
            ".",
            "-t",
            "json",
            "--include-external",
            "--include-stdlib",
            "-o",
        ])
        .arg(out)
        .args(args)
        .assert()
        .success();
    serde_json::from_slice(&fs::read(out).unwrap()).unwrap()
}

fn edges(g: &Value) -> impl Iterator<Item = (&str, &str, &Value)> {
    g["edges"].as_array().unwrap().iter().map(|e| {
        let name = |key| {
            g["callables"][e[key].as_str().unwrap()]["qualified_name"]
                .as_str()
                .unwrap()
        };
        (name("src"), name("dst"), e)
    })
}

fn indirect(g: &Value) -> BTreeSet<(&str, &str, &str)> {
    edges(g)
        .filter_map(|(src, dst, e)| {
            let resolver = e["resolver"].as_str()?;
            if !matches!(
                resolver,
                "dispatch:field-store" | "dispatch:container-roundtrip"
            ) {
                return None;
            }
            assert_eq!(e["via"]["kind"], "dynamic");
            assert_eq!(e["confidence"], "low");
            Some((src, dst, resolver))
        })
        .collect()
}

fn assert_capped(g: &Value, owner: &str, field: &str, count: u32) {
    let candidates: Vec<_> = g["unresolved"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|u| {
            u["name"] == field
                && u["src"]
                    .as_str()
                    .is_some_and(|id| g["callables"][id]["qualified_name"] == owner)
        })
        .collect();
    let [call] = candidates.as_slice() else {
        panic!("{candidates:?}")
    };
    assert_eq!(call["reason"]["stage"], "fanout-cap-exceeded");
    assert_eq!(call["reason"]["detail"]["candidates"], count);
    assert!(
        !edges(g).any(|(src, _, e)| src == owner && e["site_byte"] == call["site_byte"])
    );
}

fn c_name(name: &str) -> &str {
    name.rsplit("::").next().unwrap()
}

#[test]
fn python_field_and_list_targets_are_class_local_and_share_one_cap() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    fs::write(
        src.path().join("machine.py"),
        r#"class Machine:
    def __init__(self):
        self.stack = []
        self.slot = self.direct
        self.unproven = manager()

    def direct(self):
        pass

    def deferred(self):
        pass

    def save(self):
        self.stack.append(self.deferred)
        self.stack.append(self.direct)
        self.unproven.append(self.deferred)

    def restore(self):
        self.slot = self.stack.pop()
        self.foreign = self.unproven.pop()

    def run(self):
        self.direct()
        self.slot()
        self.foreign()

    def not_self(self):
        self = manager()
        self.slot()

class Decoy:
    def direct(self):
        pass

    def deferred(self):
        pass

    def run(self):
        self.slot()
"#,
    )
    .unwrap();
    let off = graph(src.path(), &out.path().join("off.json"), &[]);
    assert!(indirect(&off).is_empty());
    let saved = out.path().join("saved.json");
    let on = graph(
        src.path(),
        &saved,
        &["--indirect-calls", "--fanout-cap", "2", "--jobs", "1"],
    );
    assert_eq!(
        indirect(&on),
        BTreeSet::from([
            (
                "machine.Machine.run",
                "machine.Machine.direct",
                "dispatch:field-store"
            ),
            (
                "machine.Machine.run",
                "machine.Machine.deferred",
                "dispatch:container-roundtrip"
            ),
        ])
    );
    assert!(edges(&on).any(|(src, dst, e)| src == "machine.Machine.run"
        && dst == "machine.Machine.direct"
        && e["via"]["kind"] == "direct"));
    let parallel = graph(
        src.path(),
        &out.path().join("parallel.json"),
        &["--indirect-calls", "--fanout-cap", "2", "--jobs", "2"],
    );
    for key in ["callables", "edges", "unresolved"] {
        assert_eq!(on[key], parallel[key], "worker parity: {key}");
    }
    for cap in ["0", "1"] {
        let capped = graph(
            src.path(),
            &out.path().join("capped.json"),
            &["--indirect-calls", "--fanout-cap", cap],
        );
        assert!(indirect(&capped).is_empty());
        assert_capped(&capped, "machine.Machine.run", "slot", 2);
    }

    let replay = cargo_bin_cmd!("cgg")
        .args(["--from-graph"])
        .arg(&saved)
        .args(["-t", "json"])
        .assert()
        .success();
    let replayed: Value = serde_json::from_slice(&replay.get_output().stdout).unwrap();
    assert_eq!(on["edges"], replayed["edges"]);
    let rejected = cargo_bin_cmd!("cgg")
        .args(["--from-graph"])
        .arg(&saved)
        .arg("--indirect-calls")
        .assert()
        .failure();
    assert!(
        String::from_utf8_lossy(&rejected.get_output().stderr)
            .contains("--indirect-calls")
    );
}

#[test]
fn c_field_targets_require_a_visible_type_and_unshadowed_function() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    for (file, content) in [
        (
            "parser.h",
            "typedef void Handler(int);\nstruct Parser { Handler *slot; };\ntypedef struct Parser *ParserRef;\n",
        ),
        (
            "parser.c",
            r#"#include "parser.h"
static void work(int x) {}
static void more(int x) {}
static void hidden(int x) {}
void set(ParserRef p) { p->slot = work; p->slot = &more; }
void shadow(ParserRef p, Handler *hidden) { p->slot = hidden; }
void run(ParserRef p) { p->slot(0); }
"#,
        ),
        (
            "other.c",
            r#"struct Parser { void (*slot)(int); };
static void decoy(int x) {}
void set_other(struct Parser *p) { p->slot = decoy; }
void run_other(struct Parser *p) { p->slot(0); }
"#,
        ),
    ] {
        fs::write(src.path().join(file), content).unwrap();
    }
    let off = graph(src.path(), &out.path().join("off.json"), &[]);
    assert!(indirect(&off).is_empty());
    let on = graph(
        src.path(),
        &out.path().join("on.json"),
        &["--indirect-calls", "--fanout-cap", "2"],
    );
    let actual: BTreeSet<_> = indirect(&on)
        .into_iter()
        .map(|(src, dst, resolver)| (c_name(src), c_name(dst), resolver))
        .collect();
    assert_eq!(
        actual,
        BTreeSet::from([
            ("run", "work", "dispatch:field-store"),
            ("run", "more", "dispatch:field-store"),
            ("run_other", "decoy", "dispatch:field-store"),
        ])
    );
    for (src, _, edge) in
        edges(&on).filter(|(_, _, e)| e["resolver"] == "dispatch:field-store")
    {
        assert!(!edges(&on).any(|(other_src, _, other)| other_src == src
            && other["site_byte"] == edge["site_byte"]
            && other["via"]["kind"] == "external"));
    }
    let capped = graph(
        src.path(),
        &out.path().join("capped.json"),
        &["--indirect-calls", "--fanout-cap", "1"],
    );
    let run = edges(&on)
        .find(|(src, _, _)| c_name(src) == "run")
        .unwrap()
        .0;
    assert_capped(&capped, run, "slot", 2);
}
