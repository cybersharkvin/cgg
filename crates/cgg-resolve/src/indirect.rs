//! Candidate edges for calls through fields and registries.

use std::collections::{BTreeSet, HashMap, HashSet};

use cgg_core::{
    FileFacts, Graph,
    audit::{AuditFileRecord, AuditUnresolvedCall, UnresolvedReason},
    graph::{CallEdge, CallableKind, CallableNode, Confidence, Via},
    ids::{CallableId, FileId, ResolverId},
    indirect::PythonStore,
};

pub(crate) struct FieldSite<'a> {
    pub(crate) file: FileId,
    pub(crate) site_byte: u32,
    pub(crate) site_line: u32,
    pub(crate) name: &'a str,
    pub(crate) direct: Vec<CallableId>,
    pub(crate) container: Vec<CallableId>,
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
) -> IndirectOutput<'a> {
    let mut sites = Vec::new();
    collect_python(graph, facts, &mut sites);
    super::indirect_c::collect(graph, facts, &mut sites);
    let mut result = IndirectOutput::default();
    collect_registries(graph, facts, &ordinary_resolved, cap, &mut result);
    if sites.is_empty() {
        return result;
    }

    let wanted: HashSet<_> = sites
        .iter()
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
        if ordinary_resolved(site.file, site.site_byte, site.name) {
            continue;
        }
        let Some(call) = anchors.get(&key).filter(|c| c.site_line == site.site_line)
        else {
            continue;
        };
        let Some(src) = call.src else { continue };
        site.direct.sort_unstable();
        site.direct.dedup();
        site.container.sort_unstable();
        site.container.dedup();
        site.container
            .retain(|id| site.direct.binary_search(id).is_err());
        let count = site.direct.len() + site.container.len();
        if count == 0 || !result.handled.insert(key) {
            continue;
        }
        if count > cap {
            let mut capped = (*call).clone();
            capped.reason = cap_reason(count);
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

fn collect_registries<'a>(
    graph: &Graph,
    facts: &'a [FileFacts],
    ordinary_resolved: &impl Fn(FileId, u32, &str) -> bool,
    cap: usize,
    out: &mut IndirectOutput<'a>,
) {
    let resolver = ResolverId::new("dispatch:registry-callback");
    for mut site in super::indirect_registry::collect(graph, facts) {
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
                        site_byte: site.site_byte,
                        site_line: site.site_line,
                        name,
                        direct: direct.into_iter().flatten().copied().collect(),
                        container: container.into_iter().flatten().copied().collect(),
                    });
                }
            }
        }
    }
}
