use std::collections::BTreeSet;

use assert_cmd::cargo::cargo_bin_cmd;
use serde_json::Value;
use tempfile::TempDir;

#[test]
fn annotated_receivers_narrow_only_the_compatible_method_family() {
    let dir = TempDir::new().unwrap();
    std::fs::write(
        dir.path().join("model.py"),
        r#"class Job:
    def to_info_dict(self): pass
class Batch(Job):
    def to_info_dict(self): pass
class Logger:
    def to_info_dict(self): pass
class RunnerMixin:
    def to_info_dict(self): pass
class Joined(RunnerMixin, Job): pass
class Noise:
    def to_info_dict(self): pass
class Options:
    def __init__(self, job: Job):
        self.job = job
    def jobs(self) -> list[Job]: ...
def current() -> Options: ...
def pair() -> tuple[Job | Logger, str]: ...
"#,
    )
    .unwrap();
    std::fs::write(
        dir.path().join("app.py"),
        r#"from model import Job, Logger, current, pair
from typing import Any

def nested(job: Job):
    def inner():
        return job.to_info_dict()
    return inner

def field():
    ctx = current()
    return ctx.job.to_info_dict()

def items():
    return [job.to_info_dict() for job in current().jobs()]

def union():
    obj, other = pair()
    return obj.to_info_dict()

def unknown(x: Job | Any):
    return x.to_info_dict()

def rebound(x: Job, replacement):
    def later():
        return x.to_info_dict()
    x = replacement
    return later
"#,
    )
    .unwrap();
    let graph = |cap: &str| {
        let output = cargo_bin_cmd!("cgg")
            .args(["-t", "json", "--fanout-cap", cap])
            .arg(dir.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let targets = |g: &Value, caller: &str| -> BTreeSet<String> {
        g["edges"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| {
                let c = &g["callables"];
                let src = &c[e["src"].as_str()?];
                let dst = &c[e["dst"].as_str()?];
                (src["qualified_name"] == caller && dst["simple_name"] == "to_info_dict")
                    .then(|| dst["qualified_name"].as_str().unwrap().to_owned())
            })
            .collect()
    };
    let wide = graph("32");
    let family: BTreeSet<_> = [
        "model.Job.to_info_dict",
        "model.Batch.to_info_dict",
        "model.RunnerMixin.to_info_dict",
    ]
    .map(str::to_owned)
    .into();
    let mut both = family.clone();
    both.insert("model.Logger.to_info_dict".to_owned());
    let mut all = both.clone();
    all.insert("model.Noise.to_info_dict".to_owned());
    for caller in ["app.nested.inner", "app.field", "app.items"] {
        assert_eq!(targets(&wide, caller), family, "{caller}");
    }
    assert_eq!(targets(&wide, "app.union"), both);
    for caller in ["app.unknown", "app.rebound.later"] {
        assert_eq!(targets(&wide, caller), all, "{caller}");
    }
    assert!(targets(&graph("1"), "app.nested.inner").is_empty());
}
