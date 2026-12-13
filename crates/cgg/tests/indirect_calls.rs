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
        // A wrapper whose whole body is another macro call now forwards
        // the receiver slot; the call is still the invocation's.
        ("wrapped", "FORWARD(s)"),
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

#[test]
fn c_table_dispatch_uses_the_declared_slot_and_constant_index() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let header = r#"typedef int (*Step)(int);
struct Ops { Step steps[11]; int (*finish)(int); };
struct Other { Step steps[2]; int (*finish)(int); };
#define SELECTED 010U
#define CALL(o, i, n) (((o)->steps[i])(n))
#define LAST(o, n) CALL(o, SELECTED, n)
#define DONE(o, n) (((o)->finish)(n))
"#;
    fs::write(src.path().join("ops.h"), header).unwrap();
    fs::write(
        src.path().join("table.c"),
        r#"#include "ops.h"
static int first(int n) { return n; }
static int second(int n) { return n; }
static int finish_one(int n) { return n; }
static int finish_two(int n) { return n; }
static int unrelated(int n) { return n; }
#define SLOTS {first, first, first, first, first, first, first, first, second, first, first}
static const struct Ops a = {SLOTS, finish_one};
static const struct Ops b = {SLOTS, finish_two};
static const struct Other other = {{unrelated, unrelated}, unrelated};
"#,
    )
    .unwrap();
    let use_ops = r#"#include "ops.h"
int last(const struct Ops *o) { return LAST(o, 0); }
int finish(const struct Ops *o) { return DONE(o, 0); }
int variable(const struct Ops *o, int i) { return CALL(o, i, 0); }
int outside(const struct Ops *o) { return CALL(o, 11, 0); }
"#;
    fs::write(src.path().join("use.c"), use_ops).unwrap();
    let expected = |cap: &str| {
        graph(
            src.path(),
            &out.path().join(format!("cap{cap}.json")),
            &["--indirect-calls", "--fanout-cap", cap],
        )
    };
    let dynamic = |g: &Value| -> BTreeSet<(String, String)> {
        edges(g)
            .filter(|(_, _, e)| e["via"]["kind"] == "dynamic")
            .map(|(s, d, e)| {
                let s = c_name(s);
                let invocation = match s {
                    "finish" => "DONE(o, 0)",
                    "last" => "LAST(o, 0)",
                    _ => panic!("unexpected dispatch from {s} to {d}"),
                };
                assert_eq!(e["site_byte"], use_ops.find(invocation).unwrap());
                assert_eq!(e["site_line"], if s == "last" { 2 } else { 3 });
                (s.to_owned(), c_name(d).to_owned())
            })
            .collect()
    };
    let unrestricted = expected("2");
    assert_eq!(
        dynamic(&unrestricted),
        [
            ("last".into(), "second".into()),
            ("finish".into(), "finish_one".into()),
            ("finish".into(), "finish_two".into()),
        ]
        .into()
    );
    let capped = expected("1");
    assert_eq!(dynamic(&capped), [("last".into(), "second".into())].into());
    assert!(edges(&capped).any(|(s, d, _)| c_name(s) == "finish" && c_name(d) == "DONE"));
    assert!(capped["unresolved"].as_array().unwrap().iter().any(|u| {
        u["site_byte"] == use_ops.find("DONE(o, 0)").unwrap()
            && u["reason"]["stage"] == "fanout-cap-exceeded"
            && u["reason"]["detail"]["candidates"] == 2
    }));
    assert!(
        dynamic(&graph(src.path(), &out.path().join("default.json"), &[])).is_empty()
    );
}

#[test]
fn c_table_layout_skips_non_slot_members_and_uses_designators() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    fs::write(
        src.path().join("t.c"),
        r#"struct Ops { int tag; int (*cb)(int); };
struct Des { int (*cb[2])(int); int (*after)(int); };
struct Rec { struct Rec *next; int (*cb)(int); };
struct Dup { int (*cb[2])(int); };
static int one(int n) { return n; }
static int two(int n) { return n; }
static int three(int n) { return n; }
static int four(int n) { return n; }
static const struct Ops o = { 7, one };
static const struct Des d = { .cb[1] = two, .after = three };
static const struct Rec r = { 0, one };
static const struct Des e = { .cb[1] = two, .cb[1] = three };
static const struct Dup u = { .cb[1] = two, .cb[1] = four };
static const struct Dup cleared = { .cb[1] = three, .cb[1] = 0 };
enum { OFFSET = 1 };
struct Unknown { int (*slot[3])(int); };
static const struct Unknown unknown = {{ [OFFSET] = two, three }};
struct Flat { int (*pair[2])(int); int (*tail)(int); };
static const struct Flat elided = {one, two, three};
int not_a_proven_slot(const struct Unknown *p) { return p->slot[1](0); }
int not_the_second_function(const struct Flat *p) { return p->tail(0); }
int use_o(const struct Ops *p) { return p->cb(0); }
int use_u(const struct Dup *p) { return p->cb[1](0); }
int use_d(const struct Des *p) { return p->cb[1](0); }
int use_after(const struct Des *p) { return p->after(0); }
int use_r(const struct Rec *p) { return p->cb(0); }
"#,
    )
    .unwrap();
    let g = graph(
        src.path(),
        &out.path().join("g.json"),
        &["--indirect-calls", "--fanout-cap", "8"],
    );
    let mut got: Vec<(String, String)> = edges(&g)
        .filter(|(_, _, e)| e["via"]["kind"] == "dynamic")
        .map(|(s, d, _)| (c_name(s).to_owned(), c_name(d).to_owned()))
        .collect();
    got.sort();
    // `tag` is skipped without shifting `cb`; `[1]` is the second element;
    // a repeated designator keeps only the last store; the recursive
    // pointer member terminates.
    assert_eq!(
        got,
        [
            ("use_after".into(), "three".into()),
            ("use_d".into(), "three".into()),
            ("use_d".into(), "two".into()),
            ("use_o".into(), "one".into()),
            ("use_r".into(), "one".into()),
            ("use_u".into(), "four".into()),
        ]
    );
}

#[test]
fn c_table_slot_may_return_a_pointer_but_pointer_to_pointer_is_not_callable() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    fs::write(
        src.path().join("ops.h"),
        "struct Ops { const char *(*name)(int); const char **data; };\n\
         #define RUN(o, n) ((o)->name(n))\n#define DATA(o, n) ((o)->data(n))\n",
    )
    .unwrap();
    fs::write(
        src.path().join("table.c"),
        "#include \"ops.h\"\nstatic const char *make(int n) { (void)n; return 0; }\n\
         static const char *buffer;\nstatic const struct Ops ops = {make, &buffer};\n",
    )
    .unwrap();
    fs::write(
        src.path().join("use.c"),
        "#include \"ops.h\"\nint go(const struct Ops *o) { return RUN(o, 0)[0]; }\n\
         int raw(const struct Ops *o) { return DATA(o, 0)[0]; }\n",
    )
    .unwrap();
    let g = graph(
        src.path(),
        &out.path().join("g.json"),
        &["--indirect-calls"],
    );
    let dynamic: Vec<(String, String)> = edges(&g)
        .filter(|(_, _, e)| e["via"]["kind"] == "dynamic")
        .map(|(s, d, _)| (c_name(s).to_owned(), c_name(d).to_owned()))
        .collect();
    assert!(
        dynamic.contains(&("go".into(), "make".into())),
        "{dynamic:?}"
    );
    assert!(!dynamic.iter().any(|(s, _)| s == "raw"), "{dynamic:?}");
}

#[test]
fn c_positional_table_and_nested_store_join_only_their_own_inner_struct() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    fs::write(
        src.path().join("t.c"),
        r#"typedef int (*Convert)(void);
struct inner { Convert run; };
struct outer { struct inner enc; int tag; };
struct unknown { struct outer normal; };
struct false_inner { Convert run; };
struct false_outer { struct false_inner enc; int tag; };
struct false_unknown { struct false_outer normal; };
static int one(void) { return 1; }
static int two(void) { return 2; }
static int three(void) { return 3; }
static int decoy(void) { return 9; }
static int decoy2(void) { return 10; }
#define SLOT(f) {f, 0}
static const struct outer good = {SLOT(one)};
static const struct false_outer bad = {SLOT(decoy)};
static void install(struct unknown *e) { e->normal.enc.run = three; }
static void install_bad(struct false_unknown *e) { e->normal.enc.run = decoy2; }
int use_good(struct inner *p) { return p->run(); }
int use_bad(struct false_inner *p) { return p->run(); }
"#,
    )
    .unwrap();
    let g = graph(
        src.path(),
        &out.path().join("g.json"),
        &["--indirect-calls", "--fanout-cap", "8"],
    );
    // The positional table fills `inner.run` of its own `enc` member, and
    // the nested store reaches `inner.run` through `normal.enc`; neither
    // struct borrows the same-named member of the other.
    let got: BTreeSet<(String, String)> = edges(&g)
        .filter(|(_, _, e)| e["via"]["kind"] == "dynamic")
        .map(|(s, d, _)| (c_name(s).to_owned(), c_name(d).to_owned()))
        .collect();
    assert_eq!(
        got,
        BTreeSet::from([
            ("use_good".into(), "one".into()),
            ("use_good".into(), "three".into()),
            ("use_bad".into(), "decoy".into()),
            ("use_bad".into(), "decoy2".into()),
        ])
    );
    assert!(
        !edges(&g).any(|(s, d, _)| c_name(s) == "use_good"
            && matches!(c_name(d), "decoy" | "decoy2"))
    );
    assert!(
        !edges(&g)
            .any(|(s, d, _)| c_name(s) == "use_bad"
                && matches!(c_name(d), "one" | "three"))
    );
}
