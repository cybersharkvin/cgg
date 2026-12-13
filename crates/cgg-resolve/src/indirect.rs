//! Candidate edges for calls through fields and registries.

use std::collections::{BTreeSet, HashMap, HashSet};

use cgg_lang::plugins::template_instances::TemplateLookup;

use cgg_core::{
    FileFacts, Graph,
    audit::{AuditFileRecord, AuditUnresolvedCall, UnresolvedReason},
    graph::{CallEdge, CallableKind, CallableNode, Confidence, Via},
    ids::{CallableId, FileId, ResolverId},
    indirect::PythonStore,
};

pub(crate) struct FieldSite<'a> {
    pub(crate) file: FileId,
    /// Exact materialized caller when the macro came from its include site.
    pub(crate) instance_src: Option<CallableId>,
    pub(crate) site_byte: u32,
    pub(crate) site_line: u32,
    pub(crate) name: &'a str,
    /// A call inside a replacement list supplements the written macro
    /// edge; it does not replace an unresolved call to the field.
    pub(crate) macro_name: Option<&'a str>,
    pub(crate) direct: Vec<CallableId>,
    pub(crate) container: Vec<CallableId>,
}

/// A callback invocation with a known enclosing function. Its own byte,
/// not the registration's, is used both for edges and for cap diagnostics.
pub(crate) struct CallbackSite<'a> {
    pub(crate) src: CallableId,
    pub(crate) file: FileId,
    pub(crate) site_line: u32,
    pub(crate) site_byte: u32,
    pub(crate) name: &'a str,
    pub(crate) targets: Vec<CallableId>,
}

type SiteKey<'a> = (FileId, u32, &'a str);

#[derive(Debug, Default)]
pub struct IndirectOutput<'a> {
    pub edges: Vec<CallEdge>,
    pub unresolved: Vec<AuditUnresolvedCall>,
    handled: HashSet<SiteKey<'a>>,
}

impl IndirectOutput<'_> {
    /// A replacement for this exact written call: edges or a diagnostic.
    pub fn handled(&self, file: FileId, byte: u32, name: &str) -> bool {
        self.handled.contains(&(file, byte, name))
    }
}

/// Resolve field calls left in the audit buckets and Python subscript calls
/// omitted by ordinary extraction. The cap bounds distinct targets per site.
pub fn discover<'a>(
    graph: &Graph,
    facts: &'a [FileFacts],
    records: &[AuditFileRecord],
    ordinary_resolved: impl Fn(FileId, u32, &str) -> bool,
    cap: usize,
    generated: &'a TemplateLookup,
) -> IndirectOutput<'a> {
    let mut sites = Vec::new();
    collect_python(graph, facts, &mut sites);
    let mut callbacks = Vec::new();
    super::indirect_c::collect(graph, facts, generated, &mut sites, &mut callbacks);
    let mut result = IndirectOutput::default();
    emit_callbacks(
        super::indirect_registry::collect(graph, facts),
        "dispatch:registry-callback",
        &ordinary_resolved,
        cap,
        &mut result,
    );
    emit_callbacks(
        callbacks,
        "dispatch:callback-parameter",
        &ordinary_resolved,
        cap,
        &mut result,
    );
    if sites.is_empty() {
        return result;
    }

    let macro_sources = macro_sources(graph, &sites);
    let wanted: HashSet<_> = sites
        .iter()
        .filter(|s| s.macro_name.is_none())
        .map(|s| (s.file, s.site_byte, s.name))
        .collect();
    let mut anchors = HashMap::new();
    for rec in records {
        for call in rec
            .unresolved_calls
            .iter()
            .chain(&rec.external_calls)
            .chain(&rec.stdlib_calls)
        {
            let key = (call.file, call.site_byte, call.name.as_str());
            if call.src.is_some() && wanted.contains(&key) {
                anchors.entry(key).or_insert(call);
            }
        }
    }

    let field_store = ResolverId::new("dispatch:field-store");
    let roundtrip = ResolverId::new("dispatch:container-roundtrip");
    for mut site in sites {
        let key = (site.file, site.site_byte, site.name);
        let call = anchors
            .get(&key)
            .copied()
            .filter(|c| c.site_line == site.site_line);
        let src = if let Some(src) = site.instance_src {
            src
        } else if let Some(name) = site.macro_name {
            let Some(&Some(src)) =
                macro_sources.get(&(site.file, site.site_byte, site.site_line, name))
            else {
                continue;
            };
            src
        } else {
            if ordinary_resolved(site.file, site.site_byte, site.name) {
                continue;
            }
            let Some(src) = call.and_then(|c| c.src) else {
                continue;
            };
            src
        };
        site.direct.sort_unstable();
        site.direct.dedup();
        site.container.sort_unstable();
        site.container.dedup();
        site.container
            .retain(|id| site.direct.binary_search(id).is_err());
        let count = site.direct.len() + site.container.len();
        if count == 0 || (site.macro_name.is_none() && !result.handled.insert(key)) {
            continue;
        }
        if count > cap {
            let mut capped =
                if let Some(call) = call.filter(|_| site.macro_name.is_none()) {
                    let mut capped = call.clone();
                    capped.reason = cap_reason(count);
                    capped
                } else {
                    AuditUnresolvedCall::new(
                        Some(src),
                        site.file,
                        site.site_line,
                        site.site_byte,
                        site.name.to_owned(),
                        String::new(),
                        cap_reason(count),
                    )
                };
            capped.name_screen_applied = None;
            capped.project_receiver = true;
            result.unresolved.push(capped);
        } else {
            result.edges.extend(
                site.direct
                    .into_iter()
                    .map(|dst| (dst, &field_store))
                    .chain(site.container.into_iter().map(|dst| (dst, &roundtrip)))
                    .map(|(dst, resolver)| {
                        edge(src, dst, site.site_line, site.site_byte, resolver)
                    }),
            );
        }
    }
    result
}

/// Anchor an inferred body call on an actual direct edge to the written
/// macro, never on an unrelated direct call sharing its line or byte.
fn macro_sources<'a>(
    graph: &'a Graph,
    sites: &[FieldSite<'a>],
) -> HashMap<(FileId, u32, u32, &'a str), Option<CallableId>> {
    let mut sources: HashMap<_, _> = sites
        .iter()
        .filter(|s| s.instance_src.is_none())
        .filter_map(|s| Some(((s.file, s.site_byte, s.site_line, s.macro_name?), None)))
        .collect();
    if !sources.is_empty() {
        for e in &graph.edges {
            if !matches!(e.via, Via::Direct) {
                continue;
            }
            let Some(dst) = graph.callables.get(&e.dst) else {
                continue;
            };
            if !dst.attributes.iter().any(|a| a == "macro") {
                continue;
            }
            let Some(src) = graph.callables.get(&e.src) else {
                continue;
            };
            let key = (src.file, e.site_byte, e.site_line, dst.simple_name.as_str());
            if let Some(slot) = sources.get_mut(&key) {
                if slot.is_some_and(|prior| prior != e.src) {
                    sources.remove(&key);
                } else {
                    *slot = Some(e.src);
                }
            }
        }
    }
    sources
}

fn emit_callbacks<'a>(
    sites: Vec<CallbackSite<'a>>,
    resolver: &str,
    ordinary_resolved: &impl Fn(FileId, u32, &str) -> bool,
    cap: usize,
    out: &mut IndirectOutput<'a>,
) {
    if sites.is_empty() {
        return;
    }
    let resolver = ResolverId::new(resolver);
    for mut site in sites {
        let key = (site.file, site.site_byte, site.name);
        if ordinary_resolved(site.file, site.site_byte, site.name)
            || !out.handled.insert(key)
        {
            continue;
        }
        site.targets.sort_unstable();
        site.targets.dedup();
        let count = site.targets.len();
        if count == 0 || count > cap {
            let reason = if count == 0 {
                UnresolvedReason::NoCandidateCrossFile
            } else {
                cap_reason(count)
            };
            let mut call = AuditUnresolvedCall::new(
                Some(site.src),
                site.file,
                site.site_line,
                site.site_byte,
                site.name.to_owned(),
                String::new(),
                reason,
            );
            call.project_receiver = true;
            out.unresolved.push(call);
        } else {
            out.edges.extend(site.targets.into_iter().map(|dst| {
                edge(site.src, dst, site.site_line, site.site_byte, &resolver)
            }));
        }
    }
}

fn cap_reason(count: usize) -> UnresolvedReason {
    UnresolvedReason::FanoutCapExceeded {
        candidates: count as u32,
    }
}

fn edge(
    src: CallableId,
    dst: CallableId,
    site_line: u32,
    site_byte: u32,
    resolver: &ResolverId,
) -> CallEdge {
    CallEdge {
        src,
        dst,
        site_line,
        site_byte,
        confidence: Confidence::Low,
        via: Via::Dynamic,
        resolver: resolver.clone(),
        weight: 1,
        uncertain: None,
    }
}

fn collect_python<'a>(
    graph: &Graph,
    facts: &'a [FileFacts],
    out: &mut Vec<FieldSite<'a>>,
) {
    let files: HashSet<_> = facts
        .iter()
        .filter(|f| !f.python_indirect.is_empty())
        .map(|f| f.file)
        .collect();
    if files.is_empty() {
        return;
    }
    let mut methods: HashMap<(FileId, &str), Vec<&CallableNode>> = HashMap::new();
    for node in graph
        .callables
        .values()
        .filter(|n| files.contains(&n.file) && !n.synthetic)
    {
        if let Some((owner, _)) = node.qualified_name.rsplit_once('.') {
            methods.entry((node.file, owner)).or_default().push(node);
        }
    }
    for f in facts {
        for class in &f.python_indirect {
            let Some(members) = methods.get(&(f.file, class.owner.as_str())) else {
                continue;
            };
            let mut targets = HashMap::new();
            for node in members.iter().filter(|n| {
                class.start_byte <= n.start_byte && n.end_byte <= class.end_byte
            }) {
                let target = (node.kind == CallableKind::Method
                    && class.assigned.binary_search(&node.simple_name).is_err())
                .then_some(node.id);
                targets
                    .entry(node.simple_name.as_str())
                    .and_modify(|id| *id = None)
                    .or_insert(target);
            }
            let method_id = |name: &str| targets.get(name).copied().flatten();
            let mut lists = HashSet::new();
            let mut overwritten = HashSet::new();
            let mut direct: HashMap<&str, BTreeSet<CallableId>> = HashMap::new();
            for store in &class.stores {
                match store {
                    PythonStore::List { field } => {
                        lists.insert(field.as_str());
                    }
                    PythonStore::Bind { field, method } => {
                        overwritten.insert(field.as_str());
                        if let Some(id) = method_id(method) {
                            direct.entry(field).or_default().insert(id);
                        }
                    }
                    PythonStore::Opaque { field } | PythonStore::Pop { field, .. } => {
                        overwritten.insert(field.as_str());
                    }
                    PythonStore::Push { .. } => {}
                }
            }
            let mut pushed: HashMap<&str, BTreeSet<CallableId>> = HashMap::new();
            for store in &class.stores {
                if let PythonStore::Push { container, method } = store
                    && lists.contains(container.as_str())
                    && !overwritten.contains(container.as_str())
                    && let Some(id) = method_id(method)
                {
                    pushed.entry(container).or_default().insert(id);
                }
            }
            let mut from_list: HashMap<&str, BTreeSet<CallableId>> = HashMap::new();
            for store in &class.stores {
                if let PythonStore::Pop { field, container } = store
                    && let Some(ids) = pushed.get(container.as_str())
                {
                    from_list.entry(field).or_default().extend(ids);
                }
            }
            for site in &class.sites {
                let name = site.field.as_str();
                let direct = direct.get(name);
                let container = from_list.get(name);
                if direct.is_some() || container.is_some() {
                    out.push(FieldSite {
                        file: f.file,
                        instance_src: None,
                        site_byte: site.site_byte,
                        site_line: site.site_line,
                        name,
                        macro_name: None,
                        direct: direct.into_iter().flatten().copied().collect(),
                        container: container.into_iter().flatten().copied().collect(),
                    });
                }
            }
        }
    }
}
