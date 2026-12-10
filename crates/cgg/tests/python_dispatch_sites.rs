use std::path::Path;

use assert_cmd::cargo::cargo_bin_cmd;
use serde_json::Value;
use tempfile::TempDir;

fn graph(root: &Path, out: &Path, args: &[&str]) -> Value {
    cargo_bin_cmd!("cgg")
        .args(["-t", "json", "-o"])
        .arg(out)
        .args(args)
        .arg(root)
        .assert()
        .success();
    serde_json::from_slice(&std::fs::read(out).unwrap()).unwrap()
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

fn override_sites(g: &Value) -> impl Iterator<Item = (&str, &str, &Value)> {
    edges(g).filter(|(_, _, e)| e["resolver"] == "dispatch:python-override-site")
}

#[test]
fn python_override_sites_respect_the_callers_class_across_modules() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let base = "class Root:\n    def step(self):\n        return 0\nclass Left(Root):\n    def run(self):\n        return self.step()\n";
    for (name, body) in [
        ("base.py", base),
        (
            "left.py",
            "from base import Root\nclass NoSeed(Root):\n    def run(self):\n        return self.step()\n",
        ),
        (
            "leaf.py",
            "from base import Left\nfrom left import NoSeed\nclass Middle(Left):\n    pass\nclass Leaf(Middle):\n    def step(self):\n        return 1\nclass NotSeeded(NoSeed):\n    def step(self):\n        return 4\n",
        ),
        (
            "sibling.py",
            "from base import Root\nclass Sibling(Root):\n    def step(self):\n        return 2\n",
        ),
        (
            "unrelated.py",
            "class Left:\n    pass\nclass Decoy(Left):\n    def step(self):\n        return 3\n",
        ),
    ] {
        std::fs::write(src.path().join(name), body).unwrap();
    }
    let default = graph(src.path(), &out.path().join("default.json"), &[]);
    assert!(!edges(&default).any(|(_, _, e)| e["via"]["kind"] == "dynamic"));
    let initial = out.path().join("dynamic.json");
    let g = graph(src.path(), &initial, &["--dynamic-dispatch", "--jobs", "1"]);
    let matches: Vec<_> = override_sites(&g).collect();
    let [(src_name, dst_name, edge)] = matches.as_slice() else {
        panic!("{matches:?}")
    };
    assert_eq!((*src_name, *dst_name), ("base.Left.run", "leaf.Leaf.step"));
    assert_eq!(edge["site_line"], 6);
    assert_eq!(edge["site_byte"], base.find("self.step").unwrap());
    assert_eq!(edge["confidence"], "low");
    assert_eq!(edge["via"]["kind"], "dynamic");
    assert!(edges(&g).any(|(s, d, e)| s == *src_name
        && d == "base.Root.step"
        && e["via"]["kind"] == "direct"));
    assert!(edges(&g).any(|(s, d, e)| s == "base.Root.step"
        && d == "sibling.Sibling.step"
        && e["resolver"] == "dispatch:inheritance"));
    // Inheritance is known in both cases, but no override site may be
    // invented for the call the ordinary resolver left unbound.
    assert!(edges(&g).any(|(s, d, e)| s == "base.Root.step"
        && d == "leaf.NotSeeded.step"
        && e["resolver"] == "dispatch:inheritance"));
    assert!(g["unresolved"].as_array().unwrap().iter().any(|u| {
        u["name"] == "step"
            && g["callables"][u["src"].as_str().unwrap_or("")]["qualified_name"]
                == "left.NoSeed.run"
    }));
    let parallel = graph(
        src.path(),
        &out.path().join("parallel.json"),
        &["--dynamic-dispatch", "--jobs", "2"],
    );
    assert_eq!(g["edges"], parallel["edges"]);
    let replay = out.path().join("replay.json");
    cargo_bin_cmd!("cgg")
        .arg("--from-graph")
        .arg(initial)
        .args(["-t", "json", "-o"])
        .arg(&replay)
        .assert()
        .success();
    let replay: Value = serde_json::from_slice(&std::fs::read(replay).unwrap()).unwrap();
    assert_eq!(g["edges"], replay["edges"]);
}

#[test]
fn python_override_sites_require_the_bound_receiver() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    std::fs::write(
        src.path().join("example.py"),
        r#"class Root:
    def step(self):
        return 0

    @classmethod
    def identify(cls):
        return cls.class_step()

    @classmethod
    def class_step(cls):
        return 1

    async def visit(self, /):
        return self.step()

    def reassign(self, other):
        self, unused = other, None
        return self.step()

    def assign_expr(self, other):
        (self := other)
        return self.step()

    def from_loop(self, others):
        for self in others:
            pass
        return self.step()

    def wrong_parameter(actual, self):
        return self.step()

    def other_receiver(self, other):
        return other.step()

    @staticmethod
    def static(self):
        return self.step()

    def explicit(self):
        return Root.step(self)

    def nested(self):
        def helper(self):
            return self.step()
        return helper(self)

    def inner_comprehension(self, others):
        return [self.step() for self in others]

    def private(self):
        return self.__step()

    def __step(self):
        return 1

class Derived(Root):
    def step(self):
        return 2

    @classmethod
    def class_step(cls):
        return 3

    def via_super(self):
        return super().step()

    def __step(self):
        return 4
"#,
    )
    .unwrap();
    let g = graph(
        src.path(),
        &out.path().join("g.json"),
        &["--dynamic-dispatch"],
    );
    let mut pairs: Vec<_> = override_sites(&g).map(|(s, d, _)| (s, d)).collect();
    pairs.sort_unstable();
    assert_eq!(
        pairs,
        [
            ("example.Root.identify", "example.Derived.class_step"),
            ("example.Root.visit", "example.Derived.step"),
        ]
    );
}

#[test]
fn capped_python_sites_keep_the_original_call_without_a_partial_fanout() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    std::fs::write(
        src.path().join("example.py"),
        r#"class Root:
    def step(self):
        return 0
    def run(self):
        return self.step()
class First(Root):
    def step(self):
        return 1
class Second(Root):
    def step(self):
        return 2
"#,
    )
    .unwrap();
    for (cap, expected) in [
        ("0", &[][..]),
        ("1", &[][..]),
        ("2", &["example.First.step", "example.Second.step"][..]),
    ] {
        let g = graph(
            src.path(),
            &out.path().join(format!("cap-{cap}.json")),
            &["--dynamic-dispatch", "--fanout-cap", cap],
        );
        let mut names: Vec<_> = override_sites(&g).map(|(_, dst, _)| dst).collect();
        names.sort_unstable();
        assert_eq!(names, expected, "fan-out cap {cap}");
        assert!(edges(&g).any(|(s, d, e)| s == "example.Root.run"
            && d == "example.Root.step"
            && e["via"]["kind"] == "direct"));
    }
}

#[test]
fn sibling_provider_follows_receiver_mro_and_clears_only_the_resolved_call() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    std::fs::write(
        src.path().join("consumer.py"),
        "class Consumer:\n    def run(self):\n        return self.read().unknown()\n",
    )
    .unwrap();
    std::fs::write(
        src.path().join("providers.py"),
        r#"class Ancestor:
    def read(self): pass
class Left(Ancestor): pass
class Right(Ancestor):
    def read(self): pass
class Decoy:
    def read(self): pass
class Masked:
    read = None
"#,
    )
    .unwrap();
    std::fs::write(
        src.path().join("use.py"),
        r#"from consumer import Consumer
from providers import Left, Right, Decoy, Masked
class Composite(Consumer, Left, Right): pass
class Shadowed(Consumer, Decoy):
    def run(self): pass
class FieldWins(Consumer, Masked, Decoy): pass
"#,
    )
    .unwrap();
    let g = graph(
        src.path(),
        &out.path().join("g.json"),
        &["--dynamic-dispatch", "--include-external"],
    );
    let pairs: Vec<_> = edges(&g)
        .filter(|(_, _, e)| e["resolver"] == "dispatch:python-mixin-site")
        .map(|(s, d, _)| (s, d))
        .collect();
    assert_eq!(pairs, [("consumer.Consumer.run", "providers.Right.read")]);
    let unresolved = |name: &str| {
        g["unresolved"].as_array().unwrap().iter().any(|u| {
            u["name"] == name
                && g["callables"][u["src"].as_str().unwrap_or("")]["qualified_name"]
                    == "consumer.Consumer.run"
        })
    };
    assert!(!unresolved("read"));
    assert!(
        unresolved("unknown")
            || edges(&g).any(|(s, d, e)| s == "consumer.Consumer.run"
                && d.ends_with("::unknown")
                && e["via"]["kind"] == "external")
    );
}

#[test]
fn mixin_cap_counts_distinct_bodies_not_receiver_classes() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    std::fs::write(
        src.path().join("consumer.py"),
        "class Runner:\n    def run(self): return self.get()\n",
    )
    .unwrap();
    std::fs::write(
        src.path().join("joins.py"),
        r#"from consumer import Runner
class One:
    def get(self): pass
class Two:
    def get(self): pass
class A(Runner, One): pass
class B(A): pass
class C(Runner, Two): pass
"#,
    )
    .unwrap();
    for (cap, expected) in [
        ("0", &[][..]),
        ("1", &[][..]),
        ("2", &["joins.One.get", "joins.Two.get"][..]),
    ] {
        let g = graph(
            src.path(),
            &out.path().join(format!("cap-{cap}.json")),
            &["--dynamic-dispatch", "--fanout-cap", cap],
        );
        let mut targets: Vec<_> = edges(&g)
            .filter(|(s, _, e)| {
                *s == "consumer.Runner.run"
                    && e["resolver"] == "dispatch:python-mixin-site"
            })
            .map(|(_, d, _)| d)
            .collect();
        targets.sort_unstable();
        assert_eq!(targets, expected);
    }
}

#[test]
fn caller_shadowing_requires_a_receiver_preserving_delegate() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    std::fs::write(
        src.path().join("errors.py"),
        r#"import typing as t
class Root:
    @t.overload
    def show(self): ...
    def show(self): return self.format()
    def format(self): pass
class Hidden(Root):
    def show(self): return 0
    def format(self): pass
class Forward(Root):
    def show(self): return super().show()
class InheritedForward(Forward):
    def format(self): pass
class Explicit(Root):
    def show(self): return Root.show(self)
    def format(self): pass
class OtherReceiver(Root):
    def show(self, other): return Root.show(other)
    def format(self): pass
class Classic(Root):
    def show(self): return super(Classic, self).show()
    def format(self): pass
class OtherSuper(Root):
    def show(self, other): return super(OtherSuper, other).show()
    def format(self): pass
"#,
    )
    .unwrap();
    let g = graph(
        src.path(),
        &out.path().join("g.json"),
        &["--dynamic-dispatch"],
    );
    let mut targets: Vec<_> = override_sites(&g)
        .filter(|(s, _, _)| *s == "errors.Root.show")
        .map(|(_, d, _)| d)
        .collect();
    targets.sort_unstable();
    assert_eq!(
        targets,
        [
            "errors.Classic.format",
            "errors.Explicit.format",
            "errors.InheritedForward.format"
        ]
    );
}
