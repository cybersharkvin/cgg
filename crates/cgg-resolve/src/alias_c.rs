//! Bind profile-selected C aliases after materializing template instances.
//! Macro identity and declaration visibility come from the include context
//! at the physical call site, before prototype/body unification.
use cgg_core::{
    CallEdge, CallableId, Confidence, FileId, Graph, Via,
    audit::{AuditUnresolvedCall, UnresolvedReason},
    facts::FileFacts,
    graph::{CallableKind, CallableNode, Uncertainty},
};
use cgg_lang::plugins::template_instances::TemplateLookup;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Default)]
pub struct AliasOutput {
    pub edges: Vec<CallEdge>,
    pub unresolved: Vec<AuditUnresolvedCall>,
    pub handled: Vec<(FileId, u32, String)>,
}

pub fn resolve(
    graph: &Graph,
    facts: &[FileFacts],
    generated: &TemplateLookup,
) -> AliasOutput {
    let mut out = AliasOutput::default();
    if !facts.iter().any(|f| !f.c_alias_refs.is_empty()) {
        return out;
    }
    let bodies: HashSet<_> = facts
        .iter()
        .filter(|f| f.language == "c")
        .flat_map(|f| {
            f.definitions
                .iter()
                .filter(|d| d.has_body)
                .map(|d| (f.file, d.start_byte))
        })
        .collect();
    let mut sources: HashMap<FileId, Vec<&CallableNode>> = HashMap::new();
    let mut names: HashMap<&str, Vec<&CallableNode>> = HashMap::new();
    for n in graph
        .callables
        .values()
        .filter(|n| n.language == "c" && !n.synthetic && n.kind == CallableKind::Function)
    {
        names.entry(&n.simple_name).or_default().push(n);
        if bodies.contains(&(n.file, n.start_byte)) {
            sources.entry(n.file).or_default().push(n);
        }
    }
    let mut instances: HashMap<&str, Vec<(FileId, &CallableNode)>> = HashMap::new();
    for (unit, name, id) in generated.entries() {
        instances
            .entry(name)
            .or_default()
            .push((unit, &graph.callables[&id]));
    }
    let path_id: HashMap<&std::path::Path, FileId> =
        facts.iter().map(|f| (f.path.as_path(), f.file)).collect();
    let resolver = cgg_core::ids::ResolverId::new("alias:macro");
    for f in facts.iter().filter(|f| !f.c_alias_refs.is_empty()) {
        for r in &f.c_alias_refs {
            let src = sources
                .get(&f.file)
                .into_iter()
                .flatten()
                .filter(|n| n.start_byte <= r.site_byte && r.site_byte < n.end_byte)
                .min_by_key(|n| n.end_byte - n.start_byte)
                .map(|n| n.id);
            let candidates = names
                .get(r.name.as_str())
                .map(Vec::as_slice)
                .unwrap_or_default();
            let macro_key = r
                .macro_def
                .as_ref()
                .and_then(|(path, byte)| Some((*path_id.get(path.as_path())?, *byte)));
            let decls: Vec<(FileId, u32)> = r
                .decls
                .iter()
                .filter_map(|(path, byte)| Some((*path_id.get(path.as_path())?, *byte)))
                .collect();
            let target = || {
                if let Some(key) = macro_key {
                    return unique(
                        candidates
                            .iter()
                            .filter(|n| {
                                (n.file, n.start_byte) == key
                                    && n.attributes.iter().any(|a| a == "macro")
                            })
                            .map(|n| n.id),
                    );
                }
                if decls.is_empty() || generated.is_ambiguous(f.file, &r.name) {
                    return None;
                }
                let loc = |n: &CallableNode| (n.file, n.start_byte);
                let is_static = |n: &CallableNode| {
                    n.signature_hint
                        .split('(')
                        .next()
                        .unwrap_or("")
                        .split_whitespace()
                        .any(|w| w == "static")
                };
                let generated_targets = instances
                    .get(r.name.as_str())
                    .into_iter()
                    .flatten()
                    .filter(|(unit, n)| {
                        if r.local_linkage {
                            *unit == f.file && is_static(n)
                        } else {
                            !is_static(n)
                        }
                    })
                    .map(|(_, n)| n.id);
                let ordinary = candidates
                    .iter()
                    .copied()
                    .filter(|n| {
                        bodies.contains(&loc(n))
                            && !n.attributes.iter().any(|a| a == "macro")
                            && if r.local_linkage {
                                n.file == f.file || decls.contains(&loc(n))
                            } else {
                                !is_static(n)
                            }
                    })
                    .map(|n| n.id);
                let mut targets = generated_targets.chain(ordinary).peekable();
                if targets.peek().is_some() {
                    return unique(targets);
                }
                // A matching prototype with no definition in the tree remains
                // a valid callable. Never substitute a same-named foreign body.
                unique(
                    candidates
                        .iter()
                        .filter(|n| decls.contains(&loc(n)))
                        .map(|n| n.id),
                )
            };
            if let Some((src, dst)) = src.zip(target()) {
                out.edges.push(CallEdge {
                    src,
                    dst,
                    site_line: r.site_line,
                    site_byte: r.site_byte,
                    confidence: Confidence::Medium,
                    via: Via::Direct,
                    resolver: resolver.clone(),
                    weight: 1,
                    uncertain: Some(Uncertainty::Preprocessor),
                });
                out.handled.push((f.file, r.site_byte, r.spelled.clone()));
            } else {
                out.unresolved.push(AuditUnresolvedCall::new(
                    src,
                    f.file,
                    r.site_line,
                    r.site_byte,
                    r.spelled.clone(),
                    String::new(),
                    if src.is_none() {
                        UnresolvedReason::NoEnclosingCallable
                    } else {
                        UnresolvedReason::NoCandidateCrossFile
                    },
                ));
            }
        }
    }
    out
}

fn unique(mut ids: impl Iterator<Item = CallableId>) -> Option<CallableId> {
    let id = ids.next()?;
    ids.all(|other| other == id).then_some(id)
}
