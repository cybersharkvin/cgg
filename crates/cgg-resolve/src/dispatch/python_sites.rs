//! Resolve the caller and callee on the *same* possible Python receiver.
//! Declaration reachability alone cannot tell whether that receiver ever
//! executes the body containing the call.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::{
    class_scope::{QualifiedHierarchy, key_stem},
    spans::SpanIndex,
};
use cgg_core::{
    FileFacts,
    facts::PythonDelegate,
    graph::{CallEdge, CallableKind, Confidence, Graph, Via},
    ids::{CallableId, FileId, ResolverId},
};

pub(super) const MIXIN: &str = "dispatch:python-mixin-site";

type Members<'a> = HashMap<&'a str, HashMap<&'a str, Option<CallableId>>>;

struct Site<'a> {
    src: CallableId,
    name: &'a str,
    line: u32,
    byte: u32,
    seed: Option<CallableId>,
    targets: BTreeSet<CallableId>,
}

fn lookup(members: &Members<'_>, mro: &[String], name: &str) -> Option<CallableId> {
    mro.iter()
        .find_map(|class| members.get(class.as_str())?.get(name))
        .copied()
        .flatten()
}

// Only annotation stubs bound to typing's decorator may be ignored when
// choosing the executable body of an overloaded method.
fn overload_decorators(f: &FileFacts) -> HashSet<String> {
    let mut names = HashSet::new();
    for imp in f.imports.iter().filter(|i| i.scope.is_none()) {
        let typing = |s: &str| matches!(s, "typing" | "typing_extensions");
        if imp.kind == "import" {
            for (module, alias) in imp.path.split(',').zip(imp.alias.split(',')) {
                if typing(module) {
                    let bound = if alias.is_empty() { module } else { alias };
                    names.insert(format!("@{bound}.overload"));
                }
            }
        } else if imp.kind == "from-import" && typing(&imp.path) {
            for item in imp.alias.split(',').map(str::trim) {
                let (name, bound) = item.split_once(" as ").unwrap_or((item, item));
                if name == "overload" {
                    names.insert(format!("@{bound}"));
                }
            }
        }
    }
    names
}

pub(super) fn sites(
    graph: &Graph,
    facts: &[FileFacts],
    hierarchy: &QualifiedHierarchy,
    by_span: &HashMap<(FileId, u32), CallableId>,
    cap: usize,
) -> Vec<CallEdge> {
    if !facts
        .iter()
        .any(|f| f.language == "python" && f.references.iter().any(|r| r.invocant))
    {
        return Vec::new();
    }
    let mros = hierarchy.python_mros();
    let owner = |id: CallableId| {
        let c = &graph.callables[&id];
        hierarchy.def_key(c.file, c.start_byte)
    };
    let mut members = Members::new();
    let mut masks: HashMap<_, HashSet<&str>> = HashMap::new();
    let mut delegates: HashMap<CallableId, Vec<&PythonDelegate>> = HashMap::new();
    for f in facts.iter().filter(|f| f.language == "python") {
        let overloads = overload_decorators(f);
        let mut stubs = Vec::new();
        for def in &f.definitions {
            let Some(&id) = by_span.get(&(f.file, def.start_byte)) else {
                continue;
            };
            let Some(class) = owner(id) else { continue };
            if def.attributes.iter().any(|a| overloads.contains(a)) {
                stubs.push((class, def.simple_name.as_str()));
                continue;
            }
            // A property or duplicate declaration blocks lookup: do not
            // skip past it and manufacture an edge to a later base.
            members
                .entry(class)
                .or_default()
                .entry(def.simple_name.as_str())
                .and_modify(|v| *v = None)
                .or_insert(
                    (graph.callables[&id].kind != CallableKind::Property).then_some(id),
                );
        }
        for (class, name) in stubs {
            members
                .entry(class)
                .or_default()
                .entry(name)
                .or_insert(None);
        }
        if let Some(extra) = &f.python_dispatch {
            for fields in &extra.fields {
                if let Some(class) = hierarchy.class_key(f.file, &fields.owner) {
                    let slots = members.entry(class).or_default();
                    for attr in &fields.class {
                        slots.insert(attr, None);
                    }
                    masks
                        .entry(class)
                        .or_default()
                        .extend(fields.instance.iter().map(String::as_str));
                }
            }
            for (start, d) in &extra.delegates {
                if let Some(&id) = by_span.get(&(f.file, *start)) {
                    delegates.entry(id).or_default().push(d);
                }
            }
        }
    }
    // Resolve an overload stub and its implementation to the same body;
    // competing runtime targets or low-confidence guesses still block a seed.
    let mut direct = HashMap::new();
    for e in &graph.edges {
        if e.via != Via::Direct || graph.callables[&e.src].language != "python" {
            continue;
        }
        let name = graph.callables[&e.dst].simple_name.as_str();
        let target = if e.confidence == Confidence::Low {
            None
        } else if let Some(class) = owner(e.dst) {
            members
                .get(class)
                .and_then(|m| m.get(name))
                .copied()
                .flatten()
        } else {
            Some(e.dst)
        };
        direct
            .entry((e.src, e.site_byte, name))
            .and_modify(|prior| {
                if *prior != target {
                    *prior = None;
                }
            })
            .or_insert(target);
    }
    let mut sites = Vec::new();
    let mut by_caller: HashMap<CallableId, Vec<usize>> = HashMap::new();
    for f in facts.iter().filter(|f| f.language == "python") {
        if !f.references.iter().any(|r| r.invocant) {
            continue;
        }
        let spans = SpanIndex::build(&f.definitions);
        for r in f.references.iter().filter(|r| r.invocant) {
            if r.name.starts_with("__") && !r.name.ends_with("__") {
                continue;
            }
            let Some(i) = spans.enclosing(&f.definitions, r.site_byte) else {
                continue;
            };
            let Some(&src) = by_span.get(&(f.file, f.definitions[i].start_byte)) else {
                continue;
            };
            let seed = match direct.get(&(src, r.site_byte, r.name.as_str())) {
                Some(None) => continue,
                bound => bound.copied().flatten(),
            };
            by_caller.entry(src).or_default().push(sites.len());
            sites.push(Site {
                src,
                name: &r.name,
                line: r.site_line,
                byte: r.site_byte,
                seed,
                targets: BTreeSet::new(),
            });
        }
    }
    for mro in mros.values().filter(|m| m.len() > 1) {
        // An external base can define any missing method. Only the
        // prefix before it is evidence for dispatch in this tree.
        let end = mro
            .iter()
            .position(|key| !mros.contains_key(key))
            .unwrap_or(mro.len());
        let mro = &mro[..end];
        if mro.len() < 2 {
            continue;
        }
        let mut visible = HashMap::new();
        let mut masked = HashSet::new();
        for class in mro {
            if let Some(fields) = masks.get(class.as_str()) {
                masked.extend(fields.iter().copied());
            }
            if let Some(methods) = members.get(class.as_str()) {
                for (&name, &id) in methods {
                    visible.entry(name).or_insert(id);
                }
            }
        }
        let mut bodies: Vec<_> = visible
            .iter()
            .filter(|(name, _)| !masked.contains(**name))
            .filter_map(|(_, id)| *id)
            .collect();
        let mut visited = HashSet::new();
        while let Some(body) = bodies.pop() {
            if !visited.insert(body) {
                continue;
            }
            let Some(class) = owner(body) else { continue };
            // A shadowed caller can still execute through an actual super
            // or named-base call forwarding this receiver. Follow only
            // delegates in bodies that can themselves run on this receiver.
            for d in delegates.get(&body).into_iter().flatten() {
                let next = match d {
                    PythonDelegate::Super(name) => mro
                        .iter()
                        .position(|c| c == class)
                        .and_then(|i| lookup(&members, &mro[i + 1..], name)),
                    PythonDelegate::Base {
                        site_byte,
                        class: base,
                        method,
                    } => direct
                        .get(&(body, *site_byte, method.as_str()))
                        .copied()
                        .flatten()
                        .filter(|&id| {
                            owner(id).is_some_and(|target| {
                                key_stem(target) == base
                                    && mro.iter().any(|c| c == target)
                            })
                        }),
                };
                if let Some(id) = next {
                    bodies.push(id);
                }
            }
            for &index in by_caller.get(&body).into_iter().flatten() {
                let s = &mut sites[index];
                if s.targets.len() > cap || masked.contains(s.name) {
                    continue;
                }
                let Some(&Some(target)) = visible.get(s.name) else {
                    continue;
                };
                let Some(lexical) = mros.get(class) else {
                    continue;
                };
                if let Some(seed) = s.seed {
                    if seed == target || lookup(&members, lexical, s.name) != Some(seed) {
                        continue;
                    }
                } else {
                    // Only a sibling provider: an unbound call is not an
                    // excuse to add all descendants that define that name.
                    if lexical.iter().any(|c| {
                        members
                            .get(c.as_str())
                            .is_some_and(|m| m.contains_key(s.name))
                    }) {
                        continue;
                    }
                    let Some(provider) = owner(target).and_then(|p| mros.get(p)) else {
                        continue;
                    };
                    if provider.iter().any(|c| c == class) {
                        continue;
                    }
                }
                s.targets.insert(target);
            }
        }
    }
    let mut extra = Vec::new();
    let mut capped = 0;
    for s in sites {
        if s.targets.len() > cap {
            capped += 1;
            continue;
        }
        for dst in s.targets {
            extra.push(CallEdge {
                src: s.src,
                dst,
                site_line: s.line,
                site_byte: s.byte,
                confidence: Confidence::Low,
                via: Via::Dynamic,
                resolver: ResolverId::new(if s.seed.is_some() {
                    "dispatch:python-override-site"
                } else {
                    MIXIN
                }),
                weight: 1,
                uncertain: None,
            });
        }
    }
    cgg_core::profile::count("dispatch::python-site-capped", capped);
    extra
}
