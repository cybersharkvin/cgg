#!/usr/bin/env python3
"""Adapt Pysa integration expectations to cgg taint rules and score results.

Every fixture is analyzed by one cgg invocation with a `--taint-rules` file
holding one rule per Pysa (code, source kind, sink kind) observation. Rule ids
are the run keys, so findings map back to their kind pair for scoring.
"""

from __future__ import annotations

import argparse
import concurrent.futures
import dataclasses
import hashlib
import json
import re
import subprocess
from collections import defaultdict
from pathlib import Path
from typing import Any, Iterable


FORMAL_PORT = re.compile(r"^formal\(([^,\)]+)(?:,\s*position=(\d+))?")
PARTIAL_KIND = re.compile(r"Triggered\[([^\]]+)\][@:]PartialSink\[([^\]]+)\]")
NEVER_MATCHES = r"[^\s\S]"


@dataclasses.dataclass(frozen=True, order=True)
class DeclaredPort:
    callable: str
    port: str
    kind: str
    field: str


@dataclasses.dataclass
class ExpectedIssue:
    identity: str
    code: int
    callable: str
    line: int
    source_kind: str
    sink_kind: str
    source_leaves: tuple[str, ...]
    sink_leaves: tuple[str, ...]


@dataclasses.dataclass
class RuleRun:
    fixture: str
    code: int
    source_kind: str
    sink_kind: str
    sources: list[str]
    sinks: list[str]
    sanitizers: list[dict[str, str]]
    transforms: list[str]
    partner: dict[str, list[str]] | None
    expected: list[ExpectedIssue]
    approximations: list[str]

    @property
    def key(self) -> str:
        raw = f"{self.code}\0{self.source_kind}\0{self.sink_kind}".encode()
        return f"{self.code}-{hashlib.sha256(raw).hexdigest()[:12]}"

    @property
    def supported(self) -> bool:
        return bool(self.sources and self.sinks)

    def rule_json(self) -> dict[str, Any]:
        rule: dict[str, Any] = {
            "id": self.key,
            "sources": self.sources,
            "sinks": self.sinks,
            "sanitizers": self.sanitizers,
            "transforms": self.transforms,
        }
        if self.partner:
            rule["partner"] = self.partner
        return rule


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser()
    parser.add_argument("--fixtures", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--cgg-bin", default="cgg")
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--only", action="append", default=[])
    return parser.parse_args()


def load_json_stream(path: Path) -> list[dict[str, Any]]:
    text = path.read_text()
    if text.startswith("@generated"):
        text = text[len("@generated") :]
    decoder = json.JSONDecoder()
    objects: list[dict[str, Any]] = []
    offset = 0
    while offset < len(text):
        while offset < len(text) and text[offset].isspace():
            offset += 1
        if offset >= len(text):
            break
        value, offset = decoder.raw_decode(text, offset)
        if isinstance(value, dict):
            objects.append(value)
    return objects


def kind_names(taint: Iterable[dict[str, Any]]) -> set[str]:
    names: set[str] = set()
    for frame in taint:
        for kind in frame.get("kinds", []):
            name = kind.get("kind")
            if isinstance(name, str):
                names.add(name)
    return names


def trace_observations(trace: dict[str, Any]) -> list[tuple[str, tuple[str, ...]]]:
    observations: list[tuple[str, tuple[str, ...]]] = []
    for root in trace.get("roots", []):
        for kind in root.get("kinds", []):
            name = kind.get("kind")
            if not isinstance(name, str):
                continue
            leaves = tuple(
                sorted(
                    {
                        leaf["name"]
                        for leaf in kind.get("leaves", [])
                        if isinstance(leaf, dict) and isinstance(leaf.get("name"), str)
                    }
                )
            )
            observations.append((name, leaves))
    return observations


def expected_issues(objects: list[dict[str, Any]]) -> list[ExpectedIssue]:
    issues: list[ExpectedIssue] = []
    for entry in objects:
        if entry.get("kind") != "issue":
            continue
        data = entry.get("data", {})
        forward: list[tuple[str, tuple[str, ...]]] = []
        backward: list[tuple[str, tuple[str, ...]]] = []
        for trace in data.get("traces", []):
            if trace.get("name") == "forward":
                forward.extend(trace_observations(trace))
            elif trace.get("name") == "backward":
                backward.extend(trace_observations(trace))
        for source_kind, source_leaves in forward:
            for sink_kind, sink_leaves in backward:
                issues.append(
                    ExpectedIssue(
                        identity=str(
                            data.get("master_handle")
                            or f"{data['code']}:{data['callable']}:{data['line']}:{data.get('start')}:{data.get('end')}"
                        ),
                        code=int(data["code"]),
                        callable=str(data["callable"]),
                        line=int(data["line"]),
                        source_kind=source_kind,
                        sink_kind=sink_kind,
                        source_leaves=source_leaves,
                        sink_leaves=sink_leaves,
                    )
                )
    return issues


def declared_ports(objects: list[dict[str, Any]]) -> list[DeclaredPort]:
    ports: set[DeclaredPort] = set()
    model_fields = (
        ("sources", "sources"),
        ("parameter_sources", "sources"),
        ("sinks", "sinks"),
    )
    for entry in objects:
        if entry.get("kind") != "model":
            continue
        data = entry.get("data", {})
        callable_name = data.get("callable")
        if not isinstance(callable_name, str):
            continue
        for model_field, field in model_fields:
            for model_port in data.get(model_field, []):
                taint = model_port.get("taint", [])
                if not any(
                    isinstance(frame, dict) and "declaration" in frame
                    for frame in taint
                ):
                    continue
                port = model_port.get("port")
                if not isinstance(port, str):
                    continue
                for kind in kind_names(taint):
                    ports.add(DeclaredPort(callable_name, port, kind, field))
    return sorted(ports)


def sanitizer_models(objects: list[dict[str, Any]]) -> list[tuple[str, dict[str, Any]]]:
    sanitizers: list[tuple[str, dict[str, Any]]] = []
    for entry in objects:
        if entry.get("kind") != "model":
            continue
        data = entry.get("data", {})
        callable_name = data.get("callable")
        if not isinstance(callable_name, str):
            continue
        for sanitizer in data.get("sanitizers", []):
            if isinstance(sanitizer, dict):
                sanitizers.append((callable_name, sanitizer))
        for key, port in (
            ("global_sanitizer", "result"),
            ("parameters_sanitizer", "all_parameters"),
        ):
            value = data.get(key)
            if isinstance(value, dict):
                sanitizers.append((callable_name, {**value, "port": port}))
    return sanitizers


def transform_models(objects: list[dict[str, Any]], module: str) -> dict[str, list[str]]:
    """Transform kinds declared by `TaintInTaintOut[Transform[...]]` models."""
    transforms: dict[str, set[str]] = defaultdict(set)
    for entry in objects:
        if entry.get("kind") != "model":
            continue
        data = entry.get("data", {})
        callable_name = data.get("callable")
        if not isinstance(callable_name, str):
            continue
        for model_port in data.get("sinks", []):
            for frame in model_port.get("taint", []):
                if not isinstance(frame, dict) or "declaration" not in frame:
                    continue
                for kind in frame.get("kinds", []):
                    match = re.fullmatch(r"(\w+)@ExtraTraceSink", str(kind.get("kind", "")))
                    if match:
                        transforms[match.group(1)].add(callable_pattern(callable_name, module))
    return {name: sorted(patterns) for name, patterns in transforms.items()}


def transform_regex(name: str, transforms: dict[str, list[str]]) -> str:
    patterns = transforms.get(name)
    if not patterns:
        return NEVER_MATCHES
    return "|".join(f"(?:{pattern})" for pattern in patterns)


def compatible_kind(declared: str, observed: str) -> bool:
    return (
        declared == observed
        or observed.endswith("@" + declared)
        or observed.endswith(":" + declared)
        or f"[{declared}]" in observed
        or f"[{declared}]@" in observed
    )


def callable_pattern(callable_name: str, module: str) -> str:
    if callable_name == module or callable_name.startswith(module + "."):
        return re.escape(callable_name) + "$"
    leaf = callable_name.rsplit(".", 1)[-1]
    return rf"(^|\.){re.escape(leaf)}$"


def global_pattern(callable_name: str) -> str | None:
    match = re.fullmatch(r"Obj\{(.+)\}", callable_name)
    if not match:
        return None
    leaf = match.group(1).rsplit(".", 1)[-1]
    return rf"global:(^|\.){re.escape(leaf)}$"


def is_internal(callable_name: str, module: str) -> bool:
    return callable_name == module or callable_name.startswith(module + ".")


BUILTIN_CONTAINERS = (
    "dict.",
    "list.",
    "set.",
    "frozenset.",
    "tuple.",
    "str.",
    "bytes.",
    "typing.",
    "collections.",
    "builtins.",
)


def is_builtin_container(callable_name: str) -> bool:
    """Builtin container methods: cgg models their key/index precision itself."""
    return callable_name.startswith(BUILTIN_CONTAINERS)


def method_callables(objects: list[dict[str, Any]]) -> set[str]:
    """Callables whose models declare a receiver port in any model field."""
    methods: set[str] = set()
    for entry in objects:
        if entry.get("kind") != "model":
            continue
        data = entry.get("data", {})
        name = data.get("callable")
        if not isinstance(name, str):
            continue
        for field in ("sources", "parameter_sources", "sinks", "tito", "sanitizers"):
            for model_port in data.get(field, []):
                port = model_port.get("port") if isinstance(model_port, dict) else None
                match = FORMAL_PORT.match(port) if isinstance(port, str) else None
                if match and match.group(1) in {"self", "cls"} and match.group(2) == "0":
                    methods.add(name)
    return methods


def port_suffix(
    callable_name: str, port: str, module: str, methods: set[str]
) -> str | None:
    match = FORMAL_PORT.match(port)
    if not match:
        return None
    name, position = match.groups()
    name = name.lstrip("*")
    if not name or name == "$global":
        return None
    if is_internal(callable_name, module):
        return name
    if position is None:
        return None
    index = int(position)
    if callable_name in methods:
        if index == 0:
            return "self"
        index -= 1
    return f"#{index}"


def selector_for_port(
    declared: DeclaredPort, module: str, methods: set[str]
) -> tuple[str | None, str | None]:
    global_selector = global_pattern(declared.callable)
    if global_selector:
        return global_selector, "global model matched by terminal access segment"
    pattern = callable_pattern(declared.callable, module)
    access_path = "[" in declared.port
    if declared.port.startswith("result"):
        approximation = (
            f"{declared.field[:-1]} access path collapsed to return"
            if access_path
            else None
        )
        return f"{pattern}@return", approximation
    if not FORMAL_PORT.match(declared.port):
        return None, f"unsupported {declared.field} port {declared.port}"
    if declared.field == "sources" and not is_internal(declared.callable, module):
        return None, f"unsupported external parameter source {declared.callable}@{declared.port}"
    suffix = port_suffix(declared.callable, declared.port, module, methods)
    if suffix is None:
        return None, f"unsupported {declared.field} port {declared.callable}@{declared.port}"
    approximation = "access path collapsed to whole port" if access_path else None
    return f"{pattern}@{suffix}", approximation


def model_selectors(
    declarations: list[DeclaredPort],
    field: str,
    observed_kind: str,
    leaves: set[str],
    module: str,
    methods: set[str],
) -> tuple[list[str], list[str]]:
    candidates = [port for port in declarations if port.field == field]
    compatible = [port for port in candidates if compatible_kind(port.kind, observed_kind)]
    if leaves:
        leaf_candidates = [port for port in candidates if port.callable in leaves]
        if "PartialSink[" in observed_kind:
            leaf_candidates = [port for port in leaf_candidates if port in compatible]
        candidates = leaf_candidates or compatible
    else:
        candidates = compatible
    selectors: set[str] = set()
    approximations: set[str] = set()
    for candidate in candidates:
        selector, approximation = selector_for_port(candidate, module, methods)
        if selector:
            selectors.add(selector)
        if approximation:
            approximations.add(approximation)
    return sorted(selectors), sorted(approximations)


def kinds_match(kinds: Any, observed: str) -> bool:
    if kinds == "All":
        return True
    if not isinstance(kinds, list):
        return False
    for kind in kinds:
        name = kind.get("kind") if isinstance(kind, dict) else kind
        if isinstance(name, str) and compatible_kind(name, observed):
            return True
    return False


def sanitizer_specs(
    sanitizers: list[tuple[str, dict[str, Any]]],
    source_kind: str,
    sink_kind: str,
    module: str,
    methods: set[str],
) -> tuple[list[dict[str, str]], list[str]]:
    selected: set[tuple[str, str]] = set()
    unsupported: set[str] = set()
    for callable_name, sanitizer in sanitizers:
        if is_builtin_container(callable_name):
            continue
        port = sanitizer.get("port")
        tito = sanitizer.get("tito")
        scope = tito if isinstance(tito, dict) else sanitizer
        source_kinds = scope.get("sources", [])
        sink_kinds = scope.get("sinks", [])
        unscoped = not source_kinds and not sink_kinds
        source_hit = unscoped or kinds_match(source_kinds, source_kind)
        sink_hit = unscoped or kinds_match(sink_kinds, sink_kind)
        if not source_hit and not sink_hit:
            continue
        role = "all" if source_hit and sink_hit else ("source" if source_hit else "sink")
        pattern = callable_pattern(callable_name, module)
        if port == "all_parameters" and not isinstance(tito, dict):
            selected.add((f"{pattern}@*", role))
            continue
        if (isinstance(port, str) and port.startswith("result")) or (
            isinstance(tito, dict) and not unscoped
        ):
            # Kind-scoped taint-in-taint-out sanitizers cut flows through the
            # return, after any transform inside the callable.
            selected.add((f"{pattern}@return", role))
            continue
        suffix = port_suffix(callable_name, port, module, methods) if isinstance(port, str) else None
        if suffix is None:
            unsupported.add(f"unsupported sanitizer {callable_name}@{port}")
            continue
        selected.add((f"{pattern}@{suffix}", role))
    return (
        [{"selector": selector, "role": role} for selector, role in sorted(selected)],
        sorted(unsupported),
    )


def load_config(path: Path) -> dict[str, Any]:
    return json.loads(path.read_text()) if path.exists() else {}


def config_pairs(config: dict[str, Any]) -> set[tuple[int, str, str]]:
    pairs: set[tuple[int, str, str]] = set()
    for rule in config.get("rules", []):
        code = int(rule["code"])
        transforms = rule.get("transforms", [])
        for source in rule.get("sources", []):
            observed_source = "@".join([*transforms, source]) if transforms else source
            for sink in rule.get("sinks", []):
                pairs.add((code, observed_source, sink))
    return pairs


def config_rules(config: dict[str, Any]) -> dict[int, dict[str, Any]]:
    rules: dict[int, dict[str, Any]] = {}
    for rule in config.get("rules", []):
        rules[int(rule["code"])] = {"transforms": list(rule.get("transforms", []))}
    for key in ("combined_source_rules", "string_combine_rules"):
        for rule in config.get(key, []):
            rules[int(rule["code"])] = {
                "transforms": [],
                "clauses": list(rule.get("rule", [])),
                "string": key == "string_combine_rules",
            }
    return rules


def implicit_literals(config: dict[str, Any], field: str) -> list[tuple[str, str]]:
    entries = config.get(field, {}).get("literal_strings", [])
    return [
        (str(entry["kind"]), str(entry["regexp"]))
        for entry in entries
        if isinstance(entry, dict) and "kind" in entry and "regexp" in entry
    ]


def tito_models(
    objects: list[dict[str, Any]], module: str, methods: set[str], pysa_text: str
) -> list[dict[str, str]]:
    """Declared `TaintInTaintOut`/`Updates` models of fixture callables."""
    models: set[tuple[str, str]] = set()
    for entry in objects:
        if entry.get("kind") != "model":
            continue
        data = entry.get("data", {})
        name = data.get("callable")
        if not isinstance(name, str):
            continue
        # Only user-declared models: a `.pysa` definition or a model query
        # result, whose modes replace or skip cgg's own analysis.
        declared = f"def {name}(" in pysa_text or bool(
            {"Obscure", "SkipObscure", "SkipAnalysis"} & set(data.get("modes", []))
        )
        if is_builtin_container(name) or not declared:
            continue
        for tito in data.get("tito", []):
            port = tito.get("port")
            if not isinstance(port, str):
                continue
            source = port_suffix(name, port, module, methods)
            if source is None:
                continue
            for frame in tito.get("taint", []):
                if (
                    not isinstance(frame, dict)
                    or "tito_positions" in frame
                    or "local_features" in frame
                ):
                    continue
                for kind in frame.get("kinds", []):
                    label = str(kind.get("kind", ""))
                    if "length" in kind or "@" in label or ":" in label:
                        continue
                    if label == "LocalReturn":
                        target = "return"
                    else:
                        match = re.fullmatch(r"ParameterUpdate\[(.+)\]", label)
                        if not match:
                            continue
                        target = port_suffix(name, match.group(1), module, methods)
                        if target is None:
                            continue
                    models.add((f"{callable_pattern(name, module)}@{source}", target))
    return [{"selector": selector, "to": target} for selector, target in sorted(models)]


def build_rule_runs(
    fixture: Path,
    objects: list[dict[str, Any]],
    global_pairs: set[tuple[int, str, str]],
) -> tuple[list[RuleRun], list[ExpectedIssue], dict[str, Any]]:
    module = fixture.stem
    issues = expected_issues(objects)
    declarations = declared_ports(objects)
    sanitizers = sanitizer_models(objects)
    methods = method_callables(objects)
    transforms_by_name = transform_models(objects, module)
    pysa_path = fixture.with_suffix(".py.pysa")
    pysa_text = pysa_path.read_text() if pysa_path.exists() else ""
    grouped: dict[tuple[int, str, str], list[ExpectedIssue]] = defaultdict(list)
    for issue in issues:
        grouped[(issue.code, issue.source_kind, issue.sink_kind)].append(issue)

    config = load_config(fixture.with_suffix(".py.config"))
    rules_by_code = config_rules(config)
    implicit_sources = implicit_literals(config, "implicit_sources")
    implicit_sinks = implicit_literals(config, "implicit_sinks")
    configured = config_pairs(config)
    candidate_pairs = set(grouped)
    if configured:
        candidate_pairs.update(configured)
    else:
        source_kinds = {port.kind for port in declarations if port.field == "sources"}
        sink_kinds = {port.kind for port in declarations if port.field == "sinks"}
        candidate_pairs.update(
            pair
            for pair in global_pairs
            if any(compatible_kind(kind, pair[1]) for kind in source_kinds)
            and any(compatible_kind(kind, pair[2]) for kind in sink_kinds)
        )

    runs: list[RuleRun] = []
    for code, source_kind, sink_kind in sorted(candidate_pairs):
        expected = grouped.get((code, source_kind, sink_kind), [])
        source_leaves = {leaf for issue in expected for leaf in issue.source_leaves}
        sink_leaves = {leaf for issue in expected for leaf in issue.sink_leaves}
        sources, source_approximations = model_selectors(
            declarations, "sources", source_kind, source_leaves, module, methods
        )
        sinks, sink_approximations = model_selectors(
            declarations, "sinks", sink_kind, sink_leaves, module, methods
        )
        sources = sorted(
            set(sources)
            | {
                f"literal:{regexp}"
                for kind, regexp in implicit_sources
                if compatible_kind(kind, source_kind)
            }
        )
        sinks = sorted(
            set(sinks)
            | {
                f"literal:{regexp}"
                for kind, regexp in implicit_sinks
                if compatible_kind(kind, sink_kind)
            }
        )
        sanitizer_entries, sanitizer_unsupported = sanitizer_specs(
            sanitizers, source_kind, sink_kind, module, methods
        )
        approximations = set(source_approximations + sink_approximations + sanitizer_unsupported)
        rule = rules_by_code.get(code, {})
        transforms = [
            transform_regex(name, transforms_by_name) for name in rule.get("transforms", [])
        ]
        for name in rule.get("transforms", []):
            if name not in transforms_by_name:
                approximations.add(f"no transform model for {name}")
        partner = None
        partial = PARTIAL_KIND.search(sink_kind)
        if partial and rule.get("clauses"):
            triggered, primary_partial = partial.groups()
            others = [
                clause
                for clause in rule["clauses"]
                if clause.get("partial_sink") != primary_partial
            ]
            other = others[0] if others else rule["clauses"][0]
            if rule.get("string"):
                sinks = ["literal:.*"]
                partner_sinks = ["literal:.*"]
            else:
                partner_sinks, _ = model_selectors(
                    declarations,
                    "sinks",
                    f"PartialSink[{other.get('partial_sink')}]",
                    set(),
                    module,
                    methods,
                )
            partner_sources, _ = model_selectors(
                declarations, "sources", triggered, set(), module, methods
            )
            partner_sources = sorted(
                set(partner_sources)
                | {
                    f"literal:{regexp}"
                    for kind, regexp in implicit_sources
                    if compatible_kind(kind, triggered)
                }
            )
            if partner_sources and partner_sinks:
                partner = {"sources": partner_sources, "sinks": partner_sinks}
            else:
                approximations.add(
                    "combined-source partner not adaptable; precondition approximated as independent flow"
                )
        if not sources:
            approximations.add(f"no adaptable source model for {source_kind}")
        if not sinks:
            approximations.add(f"no adaptable sink model for {sink_kind}")
        runs.append(
            RuleRun(
                fixture=module,
                code=code,
                source_kind=source_kind,
                sink_kind=sink_kind,
                sources=sources,
                sinks=sinks,
                sanitizers=sanitizer_entries,
                transforms=transforms,
                partner=partner,
                expected=expected,
                approximations=sorted(approximations),
            )
        )
    extras = {
        "transforms": sorted(
            transform_regex(name, transforms_by_name) for name in transforms_by_name
        ),
        "tito": tito_models(objects, module, methods, pysa_text),
    }
    return runs, issues, extras


def unsupported_result() -> dict[str, Any]:
    return {"status": "unsupported", "exit": None, "findings": [], "stderr": ""}


def execute_fixture(
    fixture: Path,
    runs: list[RuleRun],
    extras: dict[str, Any],
    directory: Path,
    cgg_bin: str,
) -> dict[str, dict[str, Any]]:
    directory.mkdir(parents=True, exist_ok=True)
    results = {run.key: unsupported_result() for run in runs if not run.supported}
    supported = [run for run in runs if run.supported]
    if not supported:
        return results
    rules_path = directory / "rules.json"
    rules_path.write_text(
        json.dumps(
            {
                **extras,
                "rules": [run.rule_json() for run in supported],
            },
            indent=2,
            sort_keys=True,
        )
        + "\n"
    )
    report = directory / "report.json"
    report.unlink(missing_ok=True)
    command = [
        cgg_bin,
        str(fixture),
        "--lang",
        "python",
        "--jobs",
        "1",
        "--taint-format",
        "json",
        "--taint-report",
        str(report),
        "--no-graph",
        "-q",
        "--taint-rules",
        str(rules_path),
    ]
    completed = subprocess.run(command, capture_output=True, text=True, check=False)
    parsed: dict[str, Any] = {}
    if completed.returncode == 0 and report.exists():
        parsed = json.loads(report.read_text())
    by_rule: dict[str, list[dict[str, Any]]] = defaultdict(list)
    for finding in parsed.get("findings", []):
        by_rule[str(finding.get("rule"))].append(finding)
    status = "ok" if completed.returncode == 0 else "failed"
    for run in supported:
        results[run.key] = {
            "status": status,
            "exit": completed.returncode,
            "findings": by_rule.get(run.key, []),
            "stats": parsed.get("stats", {}),
            "stderr": completed.stderr,
            "command": command,
        }
    return results


def finding_sites(finding: dict[str, Any]) -> set[tuple[str, int]]:
    sites = {(str(finding.get("callable", "")), int(finding.get("line", 0)))}
    for step in finding.get("trace", []):
        sites.add((str(step.get("callable", "")), int(step.get("line", 0))))
    return sites


def main() -> int:
    args = parse_args()
    fixtures_root = args.fixtures.resolve()
    out = args.out.resolve()
    reports = out / "reports"
    out.mkdir(parents=True, exist_ok=True)

    fixtures = sorted(fixtures_root.glob("*.py"))
    if args.only:
        requested = set(args.only)
        fixtures = [fixture for fixture in fixtures if fixture.stem in requested]
    objects_by_fixture = {
        fixture.stem: load_json_stream(fixture.with_suffix(".py.models"))
        for fixture in fixtures
    }
    global_pairs: set[tuple[int, str, str]] = set()
    for objects in objects_by_fixture.values():
        global_pairs.update(
            (issue.code, issue.source_kind, issue.sink_kind)
            for issue in expected_issues(objects)
        )

    fixture_runs: dict[str, list[RuleRun]] = {}
    fixture_issues: dict[str, list[ExpectedIssue]] = {}
    fixture_extras: dict[str, dict[str, Any]] = {}
    for fixture in fixtures:
        runs, issues, extras = build_rule_runs(
            fixture, objects_by_fixture[fixture.stem], global_pairs
        )
        fixture_runs[fixture.stem] = runs
        fixture_issues[fixture.stem] = issues
        fixture_extras[fixture.stem] = extras

    results: dict[tuple[str, str], dict[str, Any]] = {}
    with concurrent.futures.ThreadPoolExecutor(max_workers=max(1, args.jobs)) as pool:
        future_to_fixture = {
            pool.submit(
                execute_fixture,
                fixture,
                fixture_runs[fixture.stem],
                fixture_extras[fixture.stem],
                reports / fixture.stem,
                args.cgg_bin,
            ): fixture
            for fixture in fixtures
        }
        for future in concurrent.futures.as_completed(future_to_fixture):
            fixture = future_to_fixture[future]
            for key, result in future.result().items():
                results[(fixture.stem, key)] = result
            for run in fixture_runs[fixture.stem]:
                result = results[(fixture.stem, run.key)]
                metadata = {
                    "fixture": run.fixture,
                    "code": run.code,
                    "source_kind": run.source_kind,
                    "sink_kind": run.sink_kind,
                    "sources": run.sources,
                    "sinks": run.sinks,
                    "sanitizers": run.sanitizers,
                    "transforms": run.transforms,
                    "partner": run.partner,
                    "approximations": run.approximations,
                    "status": result["status"],
                    "exit": result["exit"],
                    "findings": len(result["findings"]),
                    "expected_issues": len(run.expected),
                    "command": result.get("command"),
                    "stderr": result.get("stderr", ""),
                }
                (reports / fixture.stem / f"{run.key}.meta.json").write_text(
                    json.dumps(metadata, indent=2, sort_keys=True) + "\n"
                )

    rows: list[dict[str, Any]] = []
    total_pair_callable_matches = 0
    total_pair_line_matches = 0
    total_pair_observations = 0
    total_unique_issues = 0
    total_issue_callable_matches = 0
    total_issue_line_matches = 0
    total_findings = 0
    failed_runs = 0
    unsupported_runs = 0
    unsupported_expected_observations = 0
    approximated_runs = 0
    rule_runs = 0
    for fixture in fixtures:
        runs = fixture_runs[fixture.stem]
        rule_runs += len(runs)
        expected = fixture_issues[fixture.stem]
        issue_ids = {issue.identity for issue in expected}
        callable_matched_ids: set[str] = set()
        line_matched_ids: set[str] = set()
        fixture_findings = 0
        pair_callable_matches = 0
        pair_line_matches = 0
        for run in runs:
            result = results[(run.fixture, run.key)]
            findings = result["findings"]
            fixture_findings += len(findings)
            approximated_runs += int(bool(run.approximations))
            if result["status"] == "failed":
                failed_runs += 1
            elif result["status"] == "unsupported":
                unsupported_runs += 1
                unsupported_expected_observations += len(run.expected)
            sites = [finding_sites(finding) for finding in findings]
            for issue in run.expected:
                callable_hit = any(
                    any(callable_name == issue.callable for callable_name, _ in finding)
                    for finding in sites
                )
                line_hit = any((issue.callable, issue.line) in finding for finding in sites)
                pair_callable_matches += int(callable_hit)
                pair_line_matches += int(line_hit)
                if callable_hit:
                    callable_matched_ids.add(issue.identity)
                if line_hit:
                    line_matched_ids.add(issue.identity)
        total_pair_observations += len(expected)
        total_unique_issues += len(issue_ids)
        total_findings += fixture_findings
        total_pair_callable_matches += pair_callable_matches
        total_pair_line_matches += pair_line_matches
        total_issue_callable_matches += len(callable_matched_ids)
        total_issue_line_matches += len(line_matched_ids)
        rows.append(
            {
                "fixture": fixture.stem,
                "pysa_issues": len(issue_ids),
                "expected_pair_observations": len(expected),
                "rule_runs": len(runs),
                "unsupported_runs": sum(
                    results[(run.fixture, run.key)]["status"] == "unsupported"
                    for run in runs
                ),
                "failed_runs": sum(
                    results[(run.fixture, run.key)]["status"] == "failed"
                    for run in runs
                ),
                "cgg_findings": fixture_findings,
                "issue_callable_matches": len(callable_matched_ids),
                "issue_line_matches": len(line_matched_ids),
                "pair_callable_matches": pair_callable_matches,
                "pair_line_matches": pair_line_matches,
            }
        )

    positive = [row for row in rows if row["pysa_issues"] > 0]
    negative = [row for row in rows if row["pysa_issues"] == 0]
    summary = {
        "schema": "cgg.pysa-corpus.v1",
        "fixtures": len(rows),
        "pysa_positive_fixtures": len(positive),
        "pysa_negative_fixtures": len(negative),
        "cgg_positive_fixtures": sum(row["cgg_findings"] > 0 for row in rows),
        "positive_fixtures_detected": sum(row["cgg_findings"] > 0 for row in positive),
        "positive_fixtures_missed": sum(row["cgg_findings"] == 0 for row in positive),
        "negative_fixtures_with_findings": sum(row["cgg_findings"] > 0 for row in negative),
        "pysa_expected_issues": total_unique_issues,
        "expected_pair_observations": total_pair_observations,
        "cgg_findings": total_findings,
        "expected_issues_callable_matched": total_issue_callable_matches,
        "expected_issues_line_matched": total_issue_line_matches,
        "expected_pairs_callable_matched": total_pair_callable_matches,
        "expected_pairs_line_matched": total_pair_line_matches,
        "rule_runs": rule_runs,
        "cgg_invocations": sum(
            any(run.supported for run in fixture_runs[fixture.stem]) for fixture in fixtures
        ),
        "approximated_rule_runs": approximated_runs,
        "unsupported_rule_runs": unsupported_runs,
        "unsupported_expected_pair_observations": unsupported_expected_observations,
        "failed_rule_runs": failed_runs,
        "scoring": {
            "fixture_detection": "any cgg finding for a Pysa-positive fixture",
            "issue_callable_match": "at least one adapted kind pair reaches the expected Pysa issue callable in a cgg trace",
            "issue_line_match": "at least one adapted kind pair reaches the expected Pysa callable and issue line in a cgg trace",
            "pair_observation": "one source-kind/sink-kind combination attached to a Pysa issue",
            "caveat": "Pysa kinds/access paths unsupported by cgg are adapted conservatively and recorded per run",
        },
    }
    (out / "summary.json").write_text(json.dumps(summary, indent=2, sort_keys=True) + "\n")
    with (out / "results.tsv").open("w") as output:
        columns = [
            "fixture",
            "pysa_issues",
            "expected_pair_observations",
            "rule_runs",
            "unsupported_runs",
            "failed_runs",
            "cgg_findings",
            "issue_callable_matches",
            "issue_line_matches",
            "pair_callable_matches",
            "pair_line_matches",
        ]
        output.write("\t".join(columns) + "\n")
        for row in rows:
            output.write("\t".join(str(row[column]) for column in columns) + "\n")
    manifest = {
        fixture: [
            {
                "key": run.key,
                "code": run.code,
                "source_kind": run.source_kind,
                "sink_kind": run.sink_kind,
                "sources": run.sources,
                "sinks": run.sinks,
                "sanitizers": run.sanitizers,
                "transforms": run.transforms,
                "partner": run.partner,
                "expected_issues": len(run.expected),
                "approximations": run.approximations,
            }
            for run in fixture_runs[fixture]
        ]
        for fixture in sorted(fixture_runs)
    }
    (out / "manifest.json").write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n")
    print(json.dumps(summary, indent=2, sort_keys=True))
    return 1 if failed_runs else 0


if __name__ == "__main__":
    raise SystemExit(main())
