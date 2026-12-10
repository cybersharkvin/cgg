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
                "dispatch:field-store"
                    | "dispatch:container-roundtrip"
                    | "dispatch:registry-callback"
                    | "dispatch:callback-parameter"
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
fn c_callback_parameters_do_not_merge_same_named_static_runners() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    for driver in ["alpha", "beta"] {
        fs::write(src.path().join(format!("{driver}.c")), format!(
            "static void run(void (*cb)(void)) {{ cb(); }}\nstatic void {driver}(void) {{}}\nvoid register_{driver}(void) {{ run({driver}); }}\n"
        )).unwrap();
    }
    let g = graph(
        src.path(),
        &out.path().join("cap1.json"),
        &["--indirect-calls", "--fanout-cap", "1"],
    );
    let targets: Vec<_> = edges(&g)
        .filter(|(_, _, e)| e["resolver"] == "dispatch:callback-parameter")
        .map(|(_, d, e)| {
            assert_eq!(
                g["callables"][e["src"].as_str().unwrap()]["file"],
                g["callables"][e["dst"].as_str().unwrap()]["file"]
            );
            c_name(d)
        })
        .collect();
    assert_eq!(targets.len(), 2);
    assert_eq!(
        targets.into_iter().collect::<BTreeSet<_>>(),
        BTreeSet::from(["alpha", "beta"])
    );
}

#[test]
fn c_callback_parameters_join_by_resolved_function_and_position() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let runner = "#include \"run.h\"\nvoid run(int x, Hook cb, Hook unused) { cb(x); }\n";
    for (file, text) in [
        (
            "run.h",
            "typedef void (*Hook)(int);\nvoid run(int, Hook, Hook);\n",
        ),
        ("run.c", runner),
        (
            "driver.c",
            r#"#include "run.h"
static void first(int x) {}
static void second(int x) {}
static void decoy(int x) {}
void prototype_only(int);
static void replacement(Hook cb) { cb = decoy; cb(0); }
static void shadow(Hook cb) { { Hook cb = decoy; cb(0); } }
static void escaped(Hook cb) { Hook *slot = &cb; *slot = decoy; cb(0); }
void register_hooks(void) {
    run(0, first, decoy);
    run(1, &second, decoy);
    run(2, first, decoy);
    run(3, prototype_only, decoy);
    replacement(first);
    shadow(first);
    escaped(first);
}
void unknown(Hook decoy) { run(3, decoy, first); }
"#,
        ),
        (
            "isolated.c",
            r#"typedef void (*Hook)(int);
static void run_local(int x, Hook cb) { (*cb)(x); }
static void local(int x) {}
void register_local(void) { run_local(0, local); }
"#,
        ),
    ] {
        fs::write(src.path().join(file), text).unwrap();
    }
    let resolver = "dispatch:callback-parameter";
    let off = graph(src.path(), &out.path().join("off.json"), &[]);
    assert!(indirect(&off).is_empty());
    let on = graph(
        src.path(),
        &out.path().join("on.json"),
        &["--indirect-calls", "--fanout-cap", "2"],
    );
    let found: Vec<_> = edges(&on)
        .filter(|(_, _, e)| e["resolver"] == resolver)
        .collect();
    assert_eq!(found.len(), 3, "{found:?}");
    let targets: BTreeSet<_> = found
        .iter()
        .map(|(s, d, e)| {
            assert_eq!(
                c_name(s),
                if c_name(d) == "local" {
                    "run_local"
                } else {
                    "run"
                }
            );
            assert_eq!(e["via"]["kind"], "dynamic");
            assert_eq!(e["confidence"], "low");
            if c_name(d) != "local" {
                assert_eq!(e["site_line"], 2);
                assert_eq!(e["site_byte"], runner.find("cb(x)").unwrap());
            }
            c_name(d)
        })
        .collect();
    assert_eq!(targets, BTreeSet::from(["first", "second", "local"]));
    let capped = graph(
        src.path(),
        &out.path().join("capped.json"),
        &["--indirect-calls", "--fanout-cap", "1"],
    );
    let owner = found
        .iter()
        .find(|(_, d, _)| c_name(d) == "first")
        .unwrap()
        .2["src"]
        .as_str()
        .unwrap();
    let diag: Vec<_> = capped["unresolved"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|u| u["src"] == owner && u["site_byte"] == runner.find("cb(x)").unwrap())
        .collect();
    assert_eq!(diag.len(), 1, "{diag:?}");
    assert_eq!(diag[0]["reason"]["detail"]["candidates"], 2);
    assert_eq!(diag[0]["reason"]["stage"], "fanout-cap-exceeded");
    let remaining: Vec<_> = edges(&capped)
        .filter(|(_, _, e)| e["resolver"] == resolver)
        .map(|(_, d, _)| c_name(d))
        .collect();
    assert_eq!(remaining, ["local"]);
}

#[test]
fn c_macro_callback_arguments_follow_forwarded_slots_not_spelling() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let source = r#"typedef void (*Hook)(void);
void invoke(const char *label, Hook cb) { cb(); }
void yes(void) {}
void ignored(void) {}
void other(void) {}
#define REGISTER(a,b) invoke(#a,(b))
#if SWITCH
#define MAYBE(a,b) invoke(#a,a)
#else
#define MAYBE(a,b) invoke(#a,b)
#endif
void drive(void) { REGISTER(ignored, yes); MAYBE(ignored, other); }
"#;
    fs::write(src.path().join("hooks.c"), source).unwrap();
    let g = graph(
        src.path(),
        &out.path().join("on.json"),
        &["--indirect-calls"],
    );
    let actual: Vec<_> = edges(&g)
        .filter(|(_, _, e)| e["resolver"] == "dispatch:callback-parameter")
        .map(|(s, d, e)| (c_name(s), c_name(d), e["site_byte"].as_u64().unwrap()))
        .collect();
    assert_eq!(
        actual,
        [("invoke", "yes", source.find("cb();").unwrap() as u64)]
    );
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

#[test]
fn c_macro_callbacks_anchor_on_the_invocation_and_keep_typed_targets_separate() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let caller = r#"#include "api.h"
void dispatch(struct Parser *p) { RUN(&p->state); }
void direct(State *s) { RUN(s); }
void by_value(struct Parser p) { RUN(&p.state); }
void positional(struct Parser p) { APPLY(0, p.state); }
void cast(void *v) { RUN((State *)v); }
void computed(State **v) { RUN(v[1]); }
void conflict(State *s) { CHOICE(s); }
void wrapped(State *s) { FORWARD(s); }
void discarded(State *s) { LAZY(s); }
void ungrouped(struct Parser *p) { UNGROUPED(&p->state); }
void not_callable(struct Payload *s) { RUN(s); }
"#;
    for (file, content) in [
        (
            "api.h",
            r#"#ifndef API_H
#define API_H
typedef struct State { void (*slot)(void); void (*other)(void); } State;
struct Parser { State state; };
struct Payload { void *slot; };
#define RUN(s) (((s)->slot)())
#define APPLY(unused, state) (((state).slot)())
#define FORWARD(s) RUN(s)
#define IGNORE(x) ((void)0)
#define LAZY(s) IGNORE(((s)->slot)())
#define UNGROUPED(s) s->slot()
#if VARIANT
#define CHOICE(s) ((s)->slot)()
#else
#define CHOICE(s) ((s)->other)()
#endif
#endif
"#,
        ),
        ("call.c", caller),
        (
            "stores.c",
            r#"#include "api.h"
static void first(void) {}
static void second(void) {}
void assign(State *s, int which) { if (which) s->slot = first; else s->slot = &second; }
void data(struct Payload *p) { p->slot = first; }
"#,
        ),
        (
            "decoy.c",
            "struct State { void (*slot)(void); };\nstatic void wrong(void) {}\nvoid install(struct State *s) { s->slot = wrong; }\n",
        ),
    ] {
        fs::write(src.path().join(file), content).unwrap();
    }
    let off = graph(src.path(), &out.path().join("off.json"), &[]);
    assert!(indirect(&off).is_empty());
    let expected = [
        ("dispatch", "RUN(&p->state)"),
        ("direct", "RUN(s)"),
        ("by_value", "RUN(&p.state)"),
        ("positional", "APPLY(0, p.state)"),
    ];
    for cap in ["1", "2"] {
        let g = graph(
            src.path(),
            &out.path().join("on.json"),
            &["--indirect-calls", "--fanout-cap", cap],
        );
        for (owner, invocation) in expected {
            let byte = caller.find(invocation).unwrap() as u64;
            let macro_name = invocation.split_once('(').unwrap().0;
            let direct = edges(&g).any(|(s, d, e)| {
                c_name(s) == owner
                    && c_name(d) == macro_name
                    && e["site_byte"] == byte
                    && e["via"]["kind"] == "direct"
            });
            assert!(direct, "lost macro edge at {owner}");
            let targets: BTreeSet<_> = edges(&g)
                .filter(|(s, _, e)| {
                    c_name(s) == owner
                        && e["site_byte"] == byte
                        && e["resolver"] == "dispatch:field-store"
                })
                .map(|(_, d, _)| c_name(d))
                .collect();
            if cap == "1" {
                assert!(targets.is_empty());
                assert!(g["unresolved"].as_array().unwrap().iter().any(|u| u["name"]
                    == "slot"
                    && u["site_byte"] == byte
                    && u["reason"]["stage"] == "fanout-cap-exceeded"
                    && u["reason"]["detail"]["candidates"] == 2));
            } else {
                assert_eq!(targets, BTreeSet::from(["first", "second"]));
            }
        }
        assert!(
            indirect(&g)
                .iter()
                .all(|(s, _, _)| expected.iter().any(|(owner, _)| c_name(s) == *owner))
        );
    }
}

#[test]
fn fresh_c_local_narrows_before_cap_but_shared_or_modified_state_does_not() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    fs::write(
        src.path().join("state.c"),
        r#"
struct State { void (*slot)(void); void (*other)(void); };
static void a(void) {}
static void b(void) {}
void install(struct State *s) { s->slot = b; }
#define RUN(p) (((p)->slot)())
#define RESET(p) (install(p), ((p)->slot)())
void plain(void) { struct State s; s.slot = a; s.slot(); }
void macro(void) { struct State s; s.slot = b; RUN(&s); }
void escaped(void) { struct State s; s.slot = a; install(&s); RUN(&s); }
void sibling(void) { struct State s; s.slot = b; s.other = a; RUN(&s); }
void changed(void) { struct State s; s.slot = a; RESET(&s); }
void shared(struct State *s) { RUN(s); }
"#,
    )
    .unwrap();
    for (cap, all) in [("1", false), ("2", true)] {
        let g = graph(
            src.path(),
            &out.path().join("g.json"),
            &["--indirect-calls", "--fanout-cap", cap],
        );
        let targets = |owner: &str| -> BTreeSet<&str> {
            edges(&g)
                .filter(|(s, _, e)| {
                    c_name(s) == owner && e["resolver"] == "dispatch:field-store"
                })
                .map(|(_, d, _)| c_name(d))
                .collect()
        };
        assert_eq!(targets("plain"), BTreeSet::from(["a"]));
        assert_eq!(targets("macro"), BTreeSet::from(["b"]));
        for owner in ["escaped", "sibling", "changed", "shared"] {
            assert_eq!(
                targets(owner),
                if all {
                    BTreeSet::from(["a", "b"])
                } else {
                    BTreeSet::new()
                },
                "{owner}"
            );
        }
    }
}

#[test]
fn python_registry_callbacks_respect_class_and_key_without_module_nodes() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let fixtures = r#"def fallback(obj): pass
def right(obj): pass
def alternate(obj): pass
def unwanted(obj): pass

class Base:
    callbacks = {}
    alternate = {}

    @classmethod
    def register(cls, key, value):
        if 'callbacks' not in cls.__dict__:
            cls.callbacks = cls.callbacks.copy()
        cls.callbacks[key] = value

    @classmethod
    def add_alternate(cls, key, *, value):
        if 'alternate' not in cls.__dict__:
            cls.alternate = cls.alternate.copy()
        cls.alternate[key] = value

    def any(self, key):
        return self.callbacks[key](self)

    def fallback(self):
        return self.callbacks[None](self)

    def other(self):
        return self.alternate["x"](self)

class Left(Base):
    def target(self): pass

    def by_key(self, key):
        return self.callbacks[key](self)

    def literal(self):
        return self.callbacks['x'](self)

    def missing(self):
        return self.callbacks['missing'](self)

    def bytes_key(self):
        return self.callbacks[b'x'](self)

    def rebound(self, other):
        self = other
        return self.callbacks["x"](self)

class Right(Base):
    pass

class Opaque(Left):
    callbacks = unknown()

    def blocked(self):
        return self.callbacks["x"](self)

class InstanceOverride(Left):
    def __init__(self):
        self.callbacks = unknown()

    def blocked(self):
        return self.callbacks["x"](self)

class Override(Left):
    @classmethod
    def register(cls, key, value):
        value = unknown()
        cls.callbacks[key] = value

class Shadow(Base):
    pass

class Unrelated:
    callbacks = {}

    @classmethod
    def register(cls, key, value):
        cls.callbacks[key] = value

Base.register(None, fallback)
Left.register(
    "x", Left.target
)
Right.register(value=right, key="x")
Left.add_alternate("x", value=alternate)
Override.register("ignored", unwanted)
Shadow = unknown()
Shadow.register("ignored", unwanted)
Unrelated.register("x", unwanted)
"#;
    fs::write(src.path().join("machine.py"), fixtures).unwrap();
    fs::write(
        src.path().join("other.py"),
        "class Base:\n    callbacks = {}\n    @classmethod\n    def register(cls, key, value):\n        cls.callbacks[key] = value\n\ndef unrelated(obj): pass\nBase.register('x', unrelated)\n",
    )
    .unwrap();
    let off = graph(src.path(), &out.path().join("off.json"), &[]);
    assert!(indirect(&off).is_empty());
    let on = graph(
        src.path(),
        &out.path().join("on.json"),
        &["--indirect-calls", "--fanout-cap", "3"],
    );
    let expected = [
        ("machine.Base.any", "machine.fallback"),
        ("machine.Base.any", "machine.Left.target"),
        ("machine.Base.any", "machine.right"),
        ("machine.Base.fallback", "machine.fallback"),
        ("machine.Base.other", "machine.alternate"),
        ("machine.Left.by_key", "machine.fallback"),
        ("machine.Left.by_key", "machine.Left.target"),
        ("machine.Left.literal", "machine.Left.target"),
    ];
    let actual: BTreeSet<_> = indirect(&on)
        .into_iter()
        .map(|(src, dst, resolver)| {
            assert_eq!(resolver, "dispatch:registry-callback");
            (src, dst)
        })
        .collect();
    assert_eq!(actual, BTreeSet::from(expected));
    let literal_byte = fixtures.find("self.callbacks['x'](self)").unwrap();
    let [(_, _, e)] = edges(&on)
        .filter(|(src, _, e)| {
            *src == "machine.Left.literal"
                && e["resolver"] == "dispatch:registry-callback"
        })
        .collect::<Vec<_>>()[..]
    else {
        panic!("expected exactly one literal registry edge");
    };
    assert_eq!(e["site_byte"], literal_byte as u64);
    assert!(!on["callables"].as_object().unwrap().values().any(|c| {
        c["qualified_name"]
            .as_str()
            .is_some_and(|n| n.starts_with("<module>"))
    }));
    assert!(on["unresolved"].as_array().unwrap().iter().any(|call| {
        call["name"] == "self.callbacks['missing']"
            && call["reason"]["stage"] == "no-candidate-cross-file"
    }));

    let capped = graph(
        src.path(),
        &out.path().join("capped.json"),
        &["--indirect-calls", "--fanout-cap", "2"],
    );
    assert_capped(&capped, "machine.Base.any", "self.callbacks[key]", 3);
    assert!(indirect(&capped).contains(&(
        "machine.Left.literal",
        "machine.Left.target",
        "dispatch:registry-callback",
    )));
}

#[test]
fn python_registry_registration_resolves_in_its_own_modules_scope() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    fs::write(
        src.path().join("registry.py"),
        r"class Base:
    entries = {}

    @classmethod
    def register(owner, key, fn):
        if not 'entries' in owner.__dict__:
            owner.entries = owner.entries.copy()
        owner.entries[key] = fn

    def read(self, key):
        return self.entries[key](self)
",
    )
    .unwrap();
    fs::write(
        src.path().join("clients.py"),
        r"from registry import Base as Imported
from registry import Base as Masked
import registry as package

class Child(Imported):
    def own(self, key):
        return self.entries[key](self)

def child_callback(obj): pass
def base_callback(obj): pass
def alias_callback(obj): pass
def unwanted(obj): pass

Child.register('child', child_callback)
package.Base.register('base', base_callback)
Imported.register('alias', alias_callback)
Masked = unrelated()
Masked.register('wrong', unwanted)
",
    )
    .unwrap();
    let on = graph(
        src.path(),
        &out.path().join("on.json"),
        &["--indirect-calls"],
    );
    assert_eq!(
        indirect(&on),
        BTreeSet::from([
            (
                "registry.Base.read",
                "clients.child_callback",
                "dispatch:registry-callback"
            ),
            (
                "registry.Base.read",
                "clients.base_callback",
                "dispatch:registry-callback"
            ),
            (
                "registry.Base.read",
                "clients.alias_callback",
                "dispatch:registry-callback"
            ),
            (
                "clients.Child.own",
                "clients.child_callback",
                "dispatch:registry-callback"
            ),
            (
                "clients.Child.own",
                "clients.base_callback",
                "dispatch:registry-callback"
            ),
            (
                "clients.Child.own",
                "clients.alias_callback",
                "dispatch:registry-callback"
            ),
        ]),
    );
}
