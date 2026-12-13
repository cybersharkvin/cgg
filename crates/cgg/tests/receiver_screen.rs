use std::path::Path;

use assert_cmd::cargo::cargo_bin_cmd;
use serde_json::Value;
use tempfile::TempDir;

fn capture(root: &Path, output: &Path, opts: &[&str]) -> (Value, Vec<Value>) {
    cargo_bin_cmd!("cgg")
        .args(["-t", "json", "-o"])
        .arg(output)
        .args(opts)
        .arg(root)
        .assert()
        .success();
    let json = |p| serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap();
    (
        json(output.to_path_buf()),
        serde_json::from_slice(
            &std::fs::read(output.with_extension("json.audit.json")).unwrap(),
        )
        .unwrap(),
    )
}

fn caller<'a>(g: &'a Value, site: &Value) -> &'a str {
    g["callables"][site["src"].as_str().unwrap_or("")]["qualified_name"]
        .as_str()
        .unwrap_or("")
}

fn graph_sites<'a>(
    g: &'a Value,
    src: &'a str,
    name: &'a str,
    bucket: &'a str,
) -> impl Iterator<Item = &'a Value> {
    let kind = if bucket == "unresolved" {
        "unresolved"
    } else {
        "edges"
    };
    g[kind].as_array().unwrap().iter().filter(move |site| {
        caller(g, site).ends_with(src)
            && if bucket == "unresolved" {
                site["name"] == name
            } else {
                site["via"]["kind"] == bucket
                    && g["callables"][site["dst"].as_str().unwrap()]["simple_name"]
                        == name
            }
    })
}

fn audit_buckets(
    g: &Value,
    audit: &[Value],
    src: &str,
    byte: u64,
    name: &str,
) -> Vec<&'static str> {
    let mut buckets = Vec::new();
    for event in audit.iter().filter(|e| e["event"] == "file_analyzed") {
        for bucket in ["unresolved_calls", "external_calls", "stdlib_calls"] {
            if let Some(rows) = event[bucket].as_array() {
                buckets.extend(rows.iter().filter_map(|site| {
                    (caller(g, site).ends_with(src)
                        && site["site_byte"] == byte
                        && site["name"] == name)
                        .then_some(bucket)
                }));
            }
        }
    }
    buckets
}

#[test]
fn python_screen_uses_class_scoped_writes_and_a_bound_receiver() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let py = r#"import os

class Writes:
    factory = None
    def __init__(self, callback):
        self.state = callback
    def step(self):
        return self.state()  # own field
    def delegate(self, other):
        return other.state()
    def rebind(self, other):
        self = other
        return self.state()
    @classmethod
    def on_class(cls):
        return cls.factory()  # class field
    @classmethod
    def not_on_class(cls):
        return cls.state()

class Other:
    def step(self):
        return self.state()

def cwd():
    return os.getcwd()
"#;
    std::fs::write(src.path().join("calls.py"), py).unwrap();
    let (g, audit) = capture(
        src.path(),
        &out.path().join("g.json"),
        &["--include-external", "--include-stdlib"],
    );
    for (src, name, snippet) in [
        ("Writes.step", "state", "self.state()  # own field"),
        ("Writes.on_class", "factory", "cls.factory()  # class field"),
    ] {
        let byte = py.find(snippet).unwrap() as u64;
        assert_eq!(
            graph_sites(&g, src, name, "unresolved")
                .map(|s| s["site_byte"].as_u64().unwrap())
                .collect::<Vec<_>>(),
            [byte]
        );
        assert_eq!(
            audit_buckets(&g, &audit, src, byte, name),
            ["unresolved_calls"]
        );
        assert_eq!(graph_sites(&g, src, name, "external").count(), 0);
        assert_eq!(graph_sites(&g, src, name, "stdlib").count(), 0);
    }
    for src in [
        "Writes.delegate",
        "Writes.rebind",
        "Writes.not_on_class",
        "Other.step",
    ] {
        assert_eq!(
            graph_sites(&g, src, "state", "external").count(),
            1,
            "{src}"
        );
    }
    assert_eq!(graph_sites(&g, ".cwd", "getcwd", "stdlib").count(), 1);
}

#[test]
fn go_screen_requires_the_visible_stdlib_package_not_a_local_name() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let go = r#"package sample
import "go/token"
import hashpkg "crypto/hmac"

func mixed() {
    token.Lookup("if")
    {
        token := receive()
        token.Claims.Valid()
    }
    token.Lookup("else")
    hashpkg.New(nil, nil)
}

func typed(token token.Token) {
    token.String()
}

func builtin(x []int) int { return len(x) }
func opaque(x interface{}) { x.UnknownMethod() }
func alias_shadow(hashpkg interface{}) { hashpkg.New() }
"#;
    std::fs::write(src.path().join("calls.go"), go).unwrap();
    std::fs::write(
        src.path().join("third.go"),
        r#"package sample
import token "example.org/token"
func remote() { token.Lookup("else") }
"#,
    )
    .unwrap();
    std::fs::write(
        src.path().join("absent.go"),
        "package sample\nfunc absent() { token.Lookup(\"if\") }\n",
    )
    .unwrap();
    let options = ["--include-external", "--include-stdlib"];
    let (g, audit) = capture(src.path(), &out.path().join("g.json"), &options);
    assert_eq!(
        graph_sites(&g, ".opaque", "UnknownMethod", "external").count(),
        1
    );
    assert_eq!(
        graph_sites(&g, ".alias_shadow", "New", "unresolved").count(),
        1
    );
    assert_eq!(graph_sites(&g, ".alias_shadow", "New", "stdlib").count(), 0);
    assert_eq!(
        graph_sites(&g, ".alias_shadow", "New", "external").count(),
        0
    );
    let byte = go.find("token.Claims.Valid()").unwrap() as u64;
    assert_eq!(
        graph_sites(&g, ".mixed", "Valid", "unresolved")
            .map(|s| s["site_byte"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        [byte]
    );
    assert_eq!(
        audit_buckets(&g, &audit, ".mixed", byte, "Valid"),
        ["unresolved_calls"]
    );
    for bucket in ["external", "stdlib"] {
        assert_eq!(graph_sites(&g, ".mixed", "Valid", bucket).count(), 0);
    }
    assert_eq!(graph_sites(&g, ".mixed", "Lookup", "stdlib").count(), 2);
    assert_eq!(graph_sites(&g, ".mixed", "New", "stdlib").count(), 1);
    assert_eq!(graph_sites(&g, ".typed", "String", "stdlib").count(), 1);
    assert_eq!(graph_sites(&g, ".builtin", "len", "stdlib").count(), 1);
    assert_eq!(graph_sites(&g, ".remote", "Lookup", "external").count(), 1);
    assert_eq!(graph_sites(&g, ".remote", "Lookup", "stdlib").count(), 0);
    assert_eq!(graph_sites(&g, ".absent", "Lookup", "stdlib").count(), 0);
}
