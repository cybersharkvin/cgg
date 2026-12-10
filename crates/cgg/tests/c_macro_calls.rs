use std::path::Path;

use assert_cmd::cargo::cargo_bin_cmd;
use serde_json::Value;
use tempfile::TempDir;

fn graph(root: &Path, output: &Path, args: &[&str]) -> Value {
    cargo_bin_cmd!("cgg")
        .args(["-t", "json", "-o"])
        .arg(output)
        .args(args)
        .arg(root)
        .assert()
        .success();
    serde_json::from_slice(&std::fs::read(output).unwrap()).unwrap()
}

fn node<'a>(g: &'a Value, e: &Value, key: &str) -> &'a Value {
    &g["callables"][e[key].as_str().unwrap()]
}

fn inferred(g: &Value) -> impl Iterator<Item = &Value> {
    g["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["resolver"] == "c-macro-body")
}

#[test]
fn direct_macro_calls_have_invocation_coordinates_and_survive_replay() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let c = r#"static int grow(int n) { return n + 1; }
static int used(int n) { return n > 0; }
#define APPEND(n) (used(n) ? gr\
ow(n) : 0)
#define REPEAT(n) do { grow(n); grow(n); } while (0)
int caller(int n) {
    int r = APPEND(n);
    REPEAT(n);
    return r;
}
"#;
    std::fs::write(src.path().join("main.c"), c).unwrap();
    let first = out.path().join("one.json");
    let g = graph(src.path(), &first, &["--jobs", "1"]);
    let two = graph(src.path(), &out.path().join("two.json"), &["--jobs", "2"]);
    for field in ["callables", "edges", "unresolved"] {
        assert_eq!(g[field], two[field], "worker parity for {field}");
    }
    let mut targets: Vec<_> = inferred(&g)
        .map(|e| {
            assert_eq!(node(&g, e, "src")["qualified_name"], "caller");
            assert_eq!(e["confidence"], "medium");
            assert_eq!(e["via"]["kind"], "direct");
            (
                e["site_line"].as_u64().unwrap(),
                e["site_byte"].as_u64().unwrap(),
                node(&g, e, "dst")["qualified_name"].as_str().unwrap(),
            )
        })
        .collect();
    targets.sort_unstable();
    let append = c.rfind("APPEND(n)").unwrap() as u64;
    let repeat = c.rfind("REPEAT(n)").unwrap() as u64;
    assert_eq!(
        targets,
        [
            (7, append, "grow"),
            (7, append, "used"),
            (8, repeat, "grow")
        ]
    );
    for (byte, name) in [(append, "APPEND"), (repeat, "REPEAT")] {
        assert!(
            g["edges"].as_array().unwrap().iter().any(|e| {
                e["site_byte"] == byte && node(&g, e, "dst")["qualified_name"] == name
            }),
            "lost edge to {name}"
        );
    }
    let replay = out.path().join("replay.json");
    cargo_bin_cmd!("cgg")
        .arg("--from-graph")
        .arg(first)
        .args(["-t", "json", "-o"])
        .arg(&replay)
        .assert()
        .success();
    let replay: Value = serde_json::from_slice(&std::fs::read(replay).unwrap()).unwrap();
    assert_eq!(replay["edges"], g["edges"]);
}

#[test]
fn guarded_header_calls_bind_in_each_translation_unit() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let files = [
        (
            "shared.h",
            "#ifndef SHARED_H\n#define SHARED_H\nint published(void);\n#define RUN() (pick() + published())\n#endif\n",
        ),
        (
            "left.c",
            "#include \"shared.h\"\nstatic int pick(void) { return 1; }\nint left(void) { return RUN(); }\nint shadowed(int (*pick)(void)) { return RUN(); }\n",
        ),
        (
            "right.c",
            "#include \"shared.h\"\nstatic int pick(void) { return 2; }\nint right(void) { return RUN(); }\n",
        ),
        (
            "published.c",
            "#include \"shared.h\"\nint published(void) { return 3; }\n",
        ),
        ("not_included.c", "int no_include(void) { return RUN(); }\n"),
        (
            "late.c",
            "int late(void) { return RUN(); }\n#include \"shared.h\"\n",
        ),
        (
            "other.cpp",
            "static int cpp_only() { return 7; }\n#define CPP_RUN() cpp_only()\nint cpp_caller() { return CPP_RUN(); }\n",
        ),
    ];
    for (name, body) in files {
        std::fs::write(src.path().join(name), body).unwrap();
    }
    let g = graph(src.path(), &out.path().join("g.json"), &[]);
    let mut targets: Vec<_> = inferred(&g)
        .map(|e| {
            let dst = node(&g, e, "dst");
            let path = g["files"][dst["file"].as_str().unwrap()]["path"]
                .as_str()
                .unwrap();
            (
                node(&g, e, "src")["qualified_name"].as_str().unwrap(),
                dst["qualified_name"].as_str().unwrap(),
                Path::new(path).file_name().unwrap().to_str().unwrap(),
            )
        })
        .collect();
    targets.sort_unstable();
    assert_eq!(
        targets,
        [
            ("left", "pick", "left.c"),
            ("left", "published", "published.c"),
            ("right", "pick", "right.c"),
            ("right", "published", "published.c"),
            ("shadowed", "published", "published.c"),
        ]
    );
}

#[test]
fn only_active_direct_replacement_calls_are_inferred() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    std::fs::write(
        src.path().join("main.c"),
        r#"static int hit(void) { return 1; }
static int helper(void) { return 2; }
static int pasted_fn(void) { return 3; }
static int member(void) { return 4; }
static int alias(void) { return 5; }
struct callback { int (*member)(void); };
int before(void) { return PICK(); }
#define PICK() hit()
int first(void) { return PICK(); }
#undef PICK
int after_undef(void) { return PICK(); }
#define PICK() helper()
int redefined(void) { return PICK(); }
#if OPTION
#define CONDITIONAL() hit()
static int uncertain(void) { return 1; }
#else
#define CONDITIONAL() helper()
static int uncertain(void) { return 2; }
#endif
#define TARGET_ALT() uncertain()
#define INVOKE(cb) cb()
#define MEMBER(p) ((p)->member())
#define PASTE(prefix) prefix ## _fn()
#define DISCARD(x) 0
#define NESTED() DISCARD(hit())
#define SIZE() sizeof(hit())
#define SHADOW() do { int (*hit)(void) = 0; hit(); } while (0)
#define alias helper
#define ALIASED() alias()
#define NOT_IMPORTED() unanchored()
int negative(struct callback *p) {
    SHADOW();
    return CONDITIONAL() + INVOKE(hit) + MEMBER(p) + PASTE(pasted)
        + NESTED() + SIZE() + TARGET_ALT() + ALIASED() + NOT_IMPORTED();
}
"#,
    )
    .unwrap();
    std::fs::write(
        src.path().join("loose.c"),
        "int unanchored(void) { return 8; }\n",
    )
    .unwrap();
    let g = graph(
        src.path(),
        &out.path().join("g.json"),
        &["--include-external", "--include-stdlib"],
    );
    let mut targets: Vec<_> = inferred(&g)
        .map(|e| {
            (
                node(&g, e, "src")["qualified_name"].as_str().unwrap(),
                node(&g, e, "dst")["qualified_name"].as_str().unwrap(),
            )
        })
        .collect();
    targets.sort_unstable();
    assert_eq!(targets, [("first", "hit"), ("redefined", "helper")]);
}

#[test]
fn guarded_defaults_require_a_visible_binding_and_agreeing_targets() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let header = r#"#ifndef API_H
#define API_H
void run(const char *);
void other(const char *);
#ifndef EXEC
#if VERSION
#define EXEC(...) run(NAME(__VA_ARGS__))
#endif
#endif
#ifndef EXEC
#ifdef LEGACY
#define EXEC(x, line) run(#x)
#else
#define EXEC(x) run(#x)
#endif
#endif
#if CONFIG == 1
#define STEP(x) run(x)
#elif CONFIG == 2
#define STEP(x) run("two")
#else
#define STEP(x) run("three")
#endif
#if CONFIG
#define SPLIT(x) run(x)
#else
#define SPLIT(x) other(x)
#endif
#ifdef MAYBE
#define OPTIONAL(x) run(x)
#endif
#endif
"#;
    for (file, body) in [
        ("api.h", header),
        (
            "public.h",
            "#ifndef PUBLIC_H\n#define PUBLIC_H\n#ifdef __cplusplus\nextern \"C\"\n{\n#endif\n#include \"api.h\"\n#ifdef __cplusplus\n}\n#endif\n#endif\n",
        ),
        (
            "impl.c",
            "#include \"api.h\"\nvoid run(const char *s) {}\nvoid other(const char *s) {}\n",
        ),
        (
            "use.c",
            "#include \"public.h\"\nvoid good(void) { EXEC(x); STEP(x); SPLIT(x); OPTIONAL(x); }\n#undef EXEC\nvoid gone(void) { EXEC(x); }\n",
        ),
        (
            "override.c",
            "#define EXEC(x) 0\n#include \"api.h\"\nvoid overridden(void) { EXEC(x); }\n",
        ),
        (
            "unknown.c",
            "#include \"config.h\"\n#include \"api.h\"\nvoid unknown(void) { EXEC(x); }\n",
        ),
        (
            "late.c",
            "void late(void) { EXEC(x); }\n#include \"api.h\"\n",
        ),
    ] {
        std::fs::write(src.path().join(file), body).unwrap();
    }
    let g = graph(src.path(), &out.path().join("guard.json"), &[]);
    let mut targets: Vec<_> = inferred(&g)
        .map(|e| {
            (
                node(&g, e, "src")["simple_name"].as_str().unwrap(),
                node(&g, e, "dst")["simple_name"].as_str().unwrap(),
                e["site_byte"].as_u64().unwrap(),
            )
        })
        .collect();
    targets.sort_unstable();
    let source = std::fs::read_to_string(src.path().join("use.c")).unwrap();
    assert_eq!(
        targets,
        [
            ("good", "run", source.find("EXEC(x)").unwrap() as u64),
            ("good", "run", source.find("STEP(x)").unwrap() as u64),
        ]
    );
}
