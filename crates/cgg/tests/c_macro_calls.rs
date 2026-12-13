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
    let c = r#"static int hit(void) { return 1; }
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
/* A call spelled in the argument is real only if DISCARD evaluated it. */
#define NESTED() DISCARD(hit())
#define PASS(x) hit()
/* PASS reaches hit() itself, which a nested invocation now expands. */
#define FORWARD() PASS(0)
#define SIZE() sizeof(hit())
#define SHADOW() do { int (*hit)(void) = 0; hit(); } while (0)
#define alias helper
#define ALIASED() alias()
#define NOT_IMPORTED() unanchored()
int negative(struct callback *p) {
    SHADOW();
    return CONDITIONAL() + INVOKE(hit) + MEMBER(p) + PASTE(pasted)
        + NESTED() + FORWARD() + SIZE() + TARGET_ALT() + ALIASED()
        + NOT_IMPORTED();
}
"#;
    std::fs::write(src.path().join("main.c"), c).unwrap();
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
    let at = |s: &str, n: usize| c.match_indices(s).nth(n).unwrap().0 as u64;
    let mut targets: Vec<_> = inferred(&g)
        .map(|e| {
            (
                node(&g, e, "src")["qualified_name"].as_str().unwrap(),
                node(&g, e, "dst")["qualified_name"].as_str().unwrap(),
                e["site_byte"].as_u64().unwrap(),
            )
        })
        .collect();
    targets.sort_unstable();
    assert_eq!(
        targets,
        [
            ("first", "hit", at("PICK()", 2)),
            ("negative", "hit", c.rfind("FORWARD()").unwrap() as u64),
            ("redefined", "helper", c.rfind("PICK()").unwrap() as u64),
        ]
    );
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

fn line_of(src: &str, byte: usize) -> u64 {
    src[..byte].matches('\n').count() as u64 + 1
}

fn path_of<'a>(g: &'a Value, e: &Value) -> &'a str {
    g["files"][node(g, e, "dst")["file"].as_str().unwrap()]["path"]
        .as_str()
        .unwrap()
}

/// A nested call still keeps the macro written at the invocation, with a
/// direct edge and no macro-body resolver of its own.
fn assert_macro_edge(g: &Value, byte: u64, line: u64, name: &str) {
    let edge = g["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["site_byte"] == byte && node(g, e, "dst")["qualified_name"] == name)
        .unwrap_or_else(|| panic!("lost macro edge to {name} at {byte}"));
    assert_eq!(edge["site_line"], line);
    assert_eq!(edge["via"]["kind"], "direct");
    assert_ne!(edge["resolver"], "c-macro-body");
    assert!(
        node(g, edge, "dst")["attributes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a == "macro"),
        "{name} is not a macro"
    );
}

#[test]
fn nested_wrappers_across_headers_bind_each_translation_unit_leaf() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    std::fs::create_dir(src.path().join("inc")).unwrap();
    for (name, body) in [
        (
            "inc/leaf.h",
            "#ifndef LEAF_H\n#define LEAF_H\nint leaf(int n);\n#endif\n",
        ),
        (
            "inc/deep.h",
            "#ifndef DEEP_H\n#define DEEP_H\n#include \"leaf.h\"\n#define DEEP(n) leaf(n)\n#endif\n",
        ),
        (
            "inc/mid.h",
            "#ifndef MID_H\n#define MID_H\n#include \"deep.h\"\n#define MID(n) (DEEP(n) + 1)\n#endif\n",
        ),
        (
            "inc/top.h",
            "#ifndef TOP_H\n#define TOP_H\n#include \"mid.h\"\n#define TOP(n) MID(n)\n#endif\n",
        ),
    ] {
        std::fs::write(src.path().join(name), body).unwrap();
    }
    let main = "int early(int n) { return TOP(n); }\n#include \"inc/top.h\"\nint leaf(int n) { return n; }\nint caller(int n) { return TOP(n); }\n";
    std::fs::write(src.path().join("main.c"), main).unwrap();
    let other = "#include \"inc/top.h\"\nint leaf(int n) { return n + 1; }\nint other(int n) { return TOP(n); }\n";
    std::fs::write(src.path().join("other.c"), other).unwrap();
    std::fs::write(
        src.path().join("no_include.c"),
        "int leaf(int n) { return n; }\nint loose(int n) { return TOP(n); }\n",
    )
    .unwrap();

    let g = graph(src.path(), &out.path().join("g.json"), &[]);
    let mut targets: Vec<_> = inferred(&g)
        .map(|e| {
            assert_eq!(e["confidence"], "medium");
            assert_eq!(e["via"]["kind"], "direct");
            (
                node(&g, e, "src")["qualified_name"].as_str().unwrap(),
                node(&g, e, "dst")["qualified_name"].as_str().unwrap(),
                e["site_byte"].as_u64().unwrap(),
                e["site_line"].as_u64().unwrap(),
                Path::new(path_of(&g, e))
                    .file_name()
                    .unwrap()
                    .to_str()
                    .unwrap(),
            )
        })
        .collect();
    targets.sort_unstable();
    let main_at = main.rfind("TOP(n)").unwrap() as u64;
    let other_at = other.rfind("TOP(n)").unwrap() as u64;
    // `early` calls TOP before its include, so the name is not yet a macro
    // and nothing nested expands; `loose` never includes the header.
    assert_eq!(
        targets,
        [
            (
                "caller",
                "leaf",
                main_at,
                line_of(main, main_at as usize),
                "main.c"
            ),
            (
                "other",
                "leaf",
                other_at,
                line_of(other, other_at as usize),
                "other.c"
            ),
        ]
    );
    assert_macro_edge(&g, main_at, line_of(main, main_at as usize), "TOP");
    assert_macro_edge(&g, other_at, line_of(other, other_at as usize), "TOP");
    let names: Vec<_> = g["callables"]
        .as_object()
        .unwrap()
        .values()
        .filter_map(|n| n["qualified_name"].as_str())
        .collect();
    assert!(names.contains(&"MID") && names.contains(&"DEEP"));
    // Only the written macro and the leaf: no edge per intermediate level.
    for byte in [main_at, other_at] {
        let mut dsts: Vec<_> = g["edges"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["site_byte"] == byte)
            .map(|e| node(&g, e, "dst")["qualified_name"].as_str().unwrap())
            .collect();
        dsts.sort_unstable();
        assert_eq!(dsts, ["TOP", "leaf"]);
    }
}

#[test]
fn nested_cyclic_macros_terminate_and_keep_the_written_edge() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let c = "static int leaf(int n) { return n; }\nstatic int tail(int n) { return n; }\n#define RING_B(x) (RING_A(x) + leaf(x))\n#define RING_A(x) (RING_B(x) + tail(x))\nint caller(int n) { return RING_A(n); }\n";
    std::fs::write(src.path().join("main.c"), c).unwrap();
    let g = graph(src.path(), &out.path().join("g.json"), &[]);
    let at = c.rfind("RING_A(n)").unwrap() as u64;
    let mut targets: Vec<_> = inferred(&g)
        .map(|e| {
            assert_eq!(e["site_byte"], at);
            assert_eq!(e["site_line"], line_of(c, at as usize));
            node(&g, e, "dst")["qualified_name"].as_str().unwrap()
        })
        .collect();
    targets.sort_unstable();
    assert_eq!(targets, ["leaf", "tail"]);
    assert_eq!(inferred(&g).count(), 2);
    assert_macro_edge(&g, at, line_of(c, at as usize), "RING_A");
}

#[test]
fn divergent_conditional_inner_bindings_stop_at_the_wrapper() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let c = r#"static int one(int n) { return n; }
static int two(int n) { return n; }
#if MODE
#define INNER(x) one(x)
#define SAME(x) one(x)
#else
#define INNER(x) two(x)
#define SAME(x) one(x)
#endif
#define ONCE(x) one(x)
#undef ONCE
#define ONCE(x) two(x)
#define DIVERGE(x) INNER(x)
#define STEADY(x) SAME(x)
#define RESET(x) ONCE(x)
int caller(int n) {
    return DIVERGE(n) + STEADY(n) + RESET(n);
}
"#;
    std::fs::write(src.path().join("main.c"), c).unwrap();
    let g = graph(src.path(), &out.path().join("g.json"), &[]);
    let mut targets: Vec<_> = inferred(&g)
        .map(|e| {
            (
                node(&g, e, "dst")["qualified_name"].as_str().unwrap(),
                e["site_byte"].as_u64().unwrap(),
                e["site_line"].as_u64().unwrap(),
            )
        })
        .collect();
    targets.sort_unstable();
    // Agreeing branches still expand; a nondeterministic binding does not.
    let steady = c.rfind("STEADY(n)").unwrap() as u64;
    let reset = c.rfind("RESET(n)").unwrap() as u64;
    assert_eq!(
        targets,
        [
            ("one", steady, line_of(c, steady as usize)),
            ("two", reset, line_of(c, reset as usize)),
        ]
    );
    let diverge = c.rfind("DIVERGE(n)").unwrap() as u64;
    assert!(inferred(&g).all(|e| e["site_byte"] != diverge));
    for name in ["DIVERGE", "STEADY", "RESET"] {
        let byte = c.rfind(&format!("{name}(n)")).unwrap() as u64;
        assert_macro_edge(&g, byte, line_of(c, byte as usize), name);
    }
}

#[test]
fn calls_in_discarded_arguments_are_not_invented() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let c = r#"static int leaf(int n) { return n; }
#define KEEP(x) leaf(x)
#define DROP(x) 0
#define THRU(x) DROP(x)
#define LOST() DROP(leaf(1))
#define LOST2() THRU(leaf(2))
int caller(void) {
    LOST();
    LOST2();
    return KEEP(1);
}
"#;
    std::fs::write(src.path().join("main.c"), c).unwrap();
    let g = graph(src.path(), &out.path().join("g.json"), &[]);
    let mut targets: Vec<_> = inferred(&g)
        .map(|e| {
            (
                node(&g, e, "dst")["qualified_name"].as_str().unwrap(),
                e["site_byte"].as_u64().unwrap(),
            )
        })
        .collect();
    targets.sort_unstable();
    assert_eq!(targets, [("leaf", c.rfind("KEEP(1)").unwrap() as u64)]);
    for name in ["LOST", "LOST2", "KEEP"] {
        let byte = c.rfind(&format!("{name}(")).unwrap() as u64;
        assert_macro_edge(&g, byte, line_of(c, byte as usize), name);
    }
}

#[test]
fn a_local_in_the_outer_body_shadows_the_inner_leaf() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let c = r#"static int leaf(int n) { return n; }
static int real(int n) { return n; }
#define CALL(x) leaf(x)
#define OUTER(x) do { int (*leaf)(int) = real; CALL(x); } while (0)
int direct(int n) { return CALL(n); }
int caller(int n) { OUTER(n); return 0; }
"#;
    std::fs::write(src.path().join("main.c"), c).unwrap();
    let g = graph(src.path(), &out.path().join("g.json"), &[]);
    let mut targets: Vec<_> = inferred(&g)
        .map(|e| {
            (
                node(&g, e, "src")["qualified_name"].as_str().unwrap(),
                node(&g, e, "dst")["qualified_name"].as_str().unwrap(),
                e["site_byte"].as_u64().unwrap(),
            )
        })
        .collect();
    targets.sort_unstable();
    let direct = c.rfind("CALL(n)").unwrap() as u64;
    let caller = c.rfind("OUTER(n)").unwrap() as u64;
    // The block-local function pointer is not `leaf` itself.
    assert_eq!(targets, [("direct", "leaf", direct)]);
    assert_macro_edge(&g, direct, line_of(c, direct as usize), "CALL");
    assert_macro_edge(&g, caller, line_of(c, caller as usize), "OUTER");
    assert!(inferred(&g).all(|e| e["site_byte"] != caller));
}

#[test]
fn a_token_pasting_inner_macro_stops_without_a_name_and_keeps_the_edge() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let c = r#"static int x_fn(void) { return 0; }
#define PASTE(a) a ## _fn()
#define OUTER() PASTE(x)
#define PLAIN() x_fn()
int caller(void) { return OUTER() + PLAIN(); }
"#;
    std::fs::write(src.path().join("main.c"), c).unwrap();
    let g = graph(src.path(), &out.path().join("g.json"), &[]);
    let mut targets: Vec<_> = inferred(&g)
        .map(|e| {
            (
                node(&g, e, "src")["qualified_name"].as_str().unwrap(),
                node(&g, e, "dst")["qualified_name"].as_str().unwrap(),
                e["site_byte"].as_u64().unwrap(),
            )
        })
        .collect();
    targets.sort_unstable();
    let plain = c.rfind("PLAIN()").unwrap() as u64;
    assert_eq!(targets, [("caller", "x_fn", plain)]);
    assert_macro_edge(&g, plain, line_of(c, plain as usize), "PLAIN");
    let outer = c.rfind("OUTER()").unwrap() as u64;
    assert_macro_edge(&g, outer, line_of(c, outer as usize), "OUTER");
    assert!(inferred(&g).all(|e| e["site_byte"] != outer));
}

/// `count` distinct wrapper bodies, the deepest one calling `leaf`.
fn wrapper_chain(count: usize) -> (String, u64) {
    let mut source = String::from("static int leaf(int n) { return n; }\n");
    source.push_str("#define M0(x) leaf(x)\n");
    for i in 1..count {
        source.push_str(&format!("#define M{i}(x) M{}(x)\n", i - 1));
    }
    source.push_str(&format!(
        "int caller(int n) {{ return M{}(n); }}\n",
        count - 1
    ));
    let byte = source.rfind(&format!("M{}(n)", count - 1)).unwrap() as u64;
    (source, byte)
}

#[test]
fn thirty_two_distinct_bodies_expand_and_the_thirty_third_stops() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let (fits, fits_at) = wrapper_chain(32);
    let (over, over_at) = wrapper_chain(33);
    std::fs::write(src.path().join("fits.c"), &fits).unwrap();
    std::fs::write(src.path().join("over.c"), &over).unwrap();
    let g = graph(src.path(), &out.path().join("g.json"), &[]);
    let mut targets: Vec<_> = inferred(&g)
        .map(|e| {
            (
                node(&g, e, "src")["qualified_name"].as_str().unwrap(),
                e["site_byte"].as_u64().unwrap(),
                e["site_line"].as_u64().unwrap(),
            )
        })
        .collect();
    targets.sort_unstable();
    assert_eq!(
        targets,
        [("caller", fits_at, line_of(&fits, fits_at as usize))]
    );
    assert_macro_edge(&g, fits_at, line_of(&fits, fits_at as usize), "M31");
    // The 32 allowed bodies are the root plus M30..M0; the invocation of
    // the root still resolves, but the body at distance 32 does not.
    assert_macro_edge(&g, over_at, line_of(&over, over_at as usize), "M32");
    assert_eq!(
        node(&g, inferred(&g).next().expect("fits leaf"), "src")["simple_name"],
        "caller"
    );
}

#[test]
fn a_diamond_reaches_the_shared_body_once() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let c = r#"static int leaf(int n) { return n; }
#define SHARED(x) leaf(x)
#define LEFT(x) SHARED(x)
#define RIGHT(x) SHARED(x)
#define TOP(x) (LEFT(x) + RIGHT(x))
int caller(int n) { return TOP(n); }
"#;
    std::fs::write(src.path().join("main.c"), c).unwrap();
    let g = graph(src.path(), &out.path().join("g.json"), &[]);
    let at = c.rfind("TOP(n)").unwrap() as u64;
    assert_eq!(inferred(&g).count(), 1);
    let e = inferred(&g).next().unwrap();
    assert_eq!(node(&g, e, "dst")["qualified_name"], "leaf");
    assert_eq!(e["site_byte"], at);
    assert_macro_edge(&g, at, line_of(c, at as usize), "TOP");
    let names: Vec<_> = g["callables"]
        .as_object()
        .unwrap()
        .values()
        .filter_map(|n| n["qualified_name"].as_str())
        .collect();
    assert!(
        names.contains(&"LEFT") && names.contains(&"RIGHT") && names.contains(&"SHARED")
    );
}

#[test]
fn included_c_template_calls_keep_their_variant_and_physical_site() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let body = "\
#ifdef BUILD_SCAN
static int NAME(leaf)(int x) { return x; }
static int NAME(token)(int x) { return NAME(leaf)(x); }
#endif
";
    std::fs::write(src.path().join("scan_impl.c"), body).unwrap();
    let left = "#define BUILD_SCAN\n#define NAME(id) left_##id\n#include \"scan_impl.c\"\n#undef NAME\n";
    std::fs::write(
        src.path().join("both.c"),
        format!("{left}#define NAME(id) right_##id\n#include \"scan_impl.c\"\n"),
    )
    .unwrap();
    std::fs::write(src.path().join("another.c"), left).unwrap();
    std::fs::write(
        src.path().join("undone.c"),
        "#define BUILD_SCAN\n#define NAME(id) gone_##id\n#undef NAME\n#include \"scan_impl.c\"\n",
    )
    .unwrap();
    let first = out.path().join("one.json");
    let g = graph(src.path(), &first, &["--jobs", "1"]);
    let two = graph(src.path(), &out.path().join("two.json"), &["--jobs", "2"]);
    assert_eq!(g["callables"], two["callables"]);
    assert_eq!(g["edges"], two["edges"]);
    let calls = g["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| {
            matches!(
                node(&g, e, "src")["simple_name"].as_str(),
                Some("left_token" | "right_token")
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(calls.len(), 3, "{calls:?}");
    let mut seen = std::collections::BTreeSet::new();
    let mut destinations = std::collections::BTreeSet::new();
    for e in calls {
        let src = node(&g, e, "src");
        let dst = node(&g, e, "dst");
        assert_eq!(src["file"], dst["file"]);
        assert_eq!(src["start_line"], 3);
        assert_eq!(dst["start_line"], 2);
        fn includer(n: &Value) -> &str {
            n["attributes"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .find(|a| a.starts_with("template-includer:"))
                .unwrap()
        }
        assert_eq!(includer(src), includer(dst));
        assert_eq!(e["site_line"], 3);
        assert_eq!(e["site_byte"], body.rfind("NAME(leaf)").unwrap());
        let expected = match src["simple_name"].as_str().unwrap() {
            "left_token" => "left_leaf",
            "right_token" => "right_leaf",
            _ => unreachable!(),
        };
        assert_eq!(dst["simple_name"], expected);
        assert!(seen.insert(e["src"].as_str().unwrap()));
        assert!(destinations.insert(e["dst"].as_str().unwrap()));
    }
    assert!(!g["unresolved"].as_array().unwrap().iter().any(|u| {
        u["name"] == "NAME" && u["site_byte"] == body.rfind("NAME(leaf)").unwrap()
    }));
    assert!(!g["callables"].as_object().unwrap().values().any(|n| {
        n["simple_name"]
            .as_str()
            .is_some_and(|s| s.starts_with("gone_"))
    }));
    let replay = out.path().join("replay.json");
    cargo_bin_cmd!("cgg")
        .arg("--from-graph")
        .arg(first)
        .args(["-t", "json", "-o"])
        .arg(&replay)
        .assert()
        .success();
    let replay: Value = serde_json::from_slice(&std::fs::read(replay).unwrap()).unwrap();
    assert_eq!(replay["callables"], g["callables"]);
    assert_eq!(replay["edges"], g["edges"]);
}
