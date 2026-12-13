//! C field-store candidates for the opt-in indirect-call pass.
//!
//! `parser->m_processor(…)` runs whatever named function was stored into
//! the field (`parser->m_processor = contentProcessor`). Extraction records
//! both halves (`cgg_core::indirect_c`); this module joins them, but only
//! where the receiver's declared type resolves to an *exact* aggregate
//! declaration reachable from the call's own `#include` chain — no
//! yard-wide bare-tag matching.
//!
//! Bounded on purpose:
//!
//! * a receiver resolves through typedefs and pointers only when the type
//!   base is an unrelated aggregate or alias with one visible definition;
//!   two competing definitions, or a primitive base, drop the site;
//! * the field must be declared as a callable member — a direct
//!   function-pointer declarator or a typedef that ends in a function
//!   type, not some arbitrary pointer — of the resolved aggregate;
//! * the stored value resolves to exactly one function definition in the
//!   store's own file, and is not shadowed by a local at the store.
//!
//! A call written inside a macro body (`XmlTokenRole(state, …)` expanding
//! to `((state)->handler)(…)`) carries the invocation's own coordinates:
//! its lexical root and at most one projected member (`&parser->m_state`),
//! with `arrow` the final field-call operator. Those resolve the same way,
//! project first, then join on the exact final aggregate and field. A
//! macro site is only emitted with its `macro_name`; whether the matching
//! invocation edge exists, caps and emission are the caller's.
//!
//! Every direct candidate is emitted on the call's [`FieldSite`]; caps,
//! tags and edge emission are the caller's. Nothing here reads the flag.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use cgg_core::indirect_c::{
    CAggregate, CFieldSite, CIndirectFacts, CMember, CTypeBase, CTypeRef, CTypedef,
};
use cgg_core::{
    CallableId, CallableKind, FileFacts, FileId, Graph,
    graph::{Confidence, Via},
};

use cgg_lang::plugins::template_instances::TemplateLookup;

use crate::indirect::{CallbackSite, FieldSite};

#[path = "receiver_origin.rs"]
mod receiver_origin;
#[path = "table_slots.rs"]
mod table_slots;

/// A receiver type resolved to the aggregate declarations it names, with
/// the total pointer depth the type and its typedef chain write.
struct Resolved<'a> {
    aggs: Vec<(FileId, &'a CAggregate)>,
    stars: u32,
}

/// Everything the pass indexes once per run.
struct Idx<'a> {
    facts: &'a [FileFacts],
    by_file: HashMap<FileId, &'a FileFacts>,
    paths: HashMap<&'a Path, FileId>,
    /// Last path component of every file, for an include path written with
    /// directories or found from another directory.
    by_name: HashMap<&'a str, Vec<(FileId, &'a Path)>>,
    closures: HashMap<FileId, HashSet<FileId>>,
    tag: HashMap<&'a str, Vec<(FileId, &'a CAggregate)>>,
    anon: HashMap<(FileId, u32), &'a CAggregate>,
    typedefs: HashMap<&'a str, Vec<(FileId, &'a CTypedef)>>,
    /// Function definitions by file and name (macros excluded).
    defs: HashMap<FileId, HashMap<&'a str, Vec<CallableId>>>,
}

impl Idx<'_> {
    /// The witness names a store, not a function. Its RHS must resolve
    /// unambiguously in the store's file, just as in the typed store index.
    fn local_target(
        &self,
        file: FileId,
        facts: &CIndirectFacts,
        site: &CFieldSite,
    ) -> Option<CallableId> {
        let store = facts.store_at(site.local_store?)?;
        if store.shadowed
            || store.field != site.field
            || store.array != site.array
            || store.index != site.index
        {
            return None;
        }
        let [id] = self.defs.get(&file)?.get(store.value.as_str())?.as_slice() else {
            return None;
        };
        Some(*id)
    }
}

/// Push one candidate site per call that resolves to at least one
/// function stored on the same aggregate and field.
pub(crate) fn collect<'a>(
    graph: &Graph,
    facts: &'a [FileFacts],
    aliases: &'a TemplateLookup,
    out: &mut Vec<FieldSite<'a>>,
    callbacks: &mut Vec<CallbackSite<'a>>,
) {
    if facts.iter().all(|f| f.c_indirect.is_none()) {
        return;
    }
    let mut idx = Idx {
        facts,
        by_file: HashMap::new(),
        paths: HashMap::new(),
        by_name: HashMap::new(),
        closures: HashMap::new(),
        tag: HashMap::new(),
        anon: HashMap::new(),
        typedefs: HashMap::new(),
        defs: HashMap::new(),
    };
    for f in facts {
        idx.by_file.insert(f.file, f);
        idx.paths.insert(f.path.as_path(), f.file);
        if let Some(name) = f.path.file_name().and_then(|n| n.to_str()) {
            idx.by_name
                .entry(name)
                .or_default()
                .push((f.file, f.path.as_path()));
        }
        let Some(cf) = f.c_indirect.as_deref() else {
            continue;
        };
        for t in &cf.typedefs {
            idx.typedefs
                .entry(t.name.as_str())
                .or_default()
                .push((f.file, t));
        }
        for a in &cf.aggregates {
            if !a.tag.is_empty() {
                idx.tag.entry(a.tag.as_str()).or_default().push((f.file, a));
            }
            if a.tag.is_empty() && !a.alias.is_empty() {
                idx.anon.insert((f.file, a.decl_byte), a);
            }
        }
    }
    for node in graph.callables.values() {
        if node.language != "c"
            || node.synthetic
            || node.qualified_name.starts_with('<')
            || node.attributes.iter().any(|a| a == "macro")
            || !matches!(node.kind, CallableKind::Function | CallableKind::Method)
        {
            continue;
        }
        idx.defs
            .entry(node.file)
            .or_default()
            .entry(node.simple_name.as_str())
            .or_default()
            .push(node.id);
    }
    idx.collect_callbacks(graph, facts, callbacks);

    // Validate every store once, into an index keyed by the exact
    // aggregate declaration and field it stores on. A site then only
    // looks its own declaration keys up, instead of re-resolving every
    // store's type, member and target per call.
    let stores = idx.stores();
    let mut stored: HashMap<SlotKey<'_>, Vec<CallableId>> = HashMap::new();
    for (sfile, store) in &stores {
        if store.shadowed || store.array != store.index.is_some() {
            continue;
        }
        let Some((owner, decl_byte, member)) = idx.store_slot(
            *sfile,
            &store.recv,
            &store.projection,
            store.arrow,
            &store.field,
        ) else {
            continue;
        };
        if member.array != store.array {
            continue;
        }
        if let Some(id) = idx.value_target(*sfile, &store.value) {
            push_unique(
                stored
                    .entry((owner, decl_byte, store.field.as_str(), store.index))
                    .or_default(),
                id,
            );
        }
    }
    let origin = receiver_origin::build(&mut idx);
    let slots = table_slots::collect(&mut idx, aliases, origin.is_some());

    for f in facts {
        let Some(cf) = f.c_indirect.as_deref() else {
            continue;
        };
        if cf.sites.is_empty() && cf.included_sites.is_empty() {
            continue;
        }
        let closure = idx.closure(f.file);
        let included = cf.included_sites.iter().filter_map(|c| {
            let src = aliases.field_owner(f.file, c.include_byte, c.site.site_byte)?;
            Some((&c.site, src))
        });
        for (site, instance) in cf
            .sites
            .iter()
            .map(|s| (s, None))
            .chain(included.map(|(s, src)| (s, Some(src))))
        {
            let Some(recv) = idx.site_receiver(site, f.file, &closure) else {
                continue;
            };
            if !fits_arrow(site.arrow, recv.stars) {
                continue;
            }
            // A macro invocation's receiver must name one exact aggregate
            // definition; an ordinary written call may still pool
            // agreeing declarations as before.
            let (owner, exact, member) =
                match idx.member_definition(&recv.aggs, &site.field) {
                    Some((owner, decl_byte, m)) => (owner, Some(decl_byte), m),
                    None if site.macro_name.is_some() => continue,
                    None => {
                        let Some(owner) = recv.aggs.iter().find_map(|(file, agg)| {
                            agg.member(&site.field).map(|_| *file)
                        }) else {
                            continue;
                        };
                        let Some(m) = idx.member(&recv.aggs, &site.field) else {
                            continue;
                        };
                        (owner, None, m)
                    }
                };
            let mclosure = idx.closure(owner);
            if !idx.callable_member(&member.ty, member.function_pointer, &mclosure) {
                continue;
            }
            // A table call joins one element only; without a proved index
            // the element (and so the function) is unknown.
            if member.array != site.array {
                continue;
            }
            if site.array && site.index.is_none() {
                continue;
            }
            // A receiver the origin proves closed is read only through
            // its accessor's objects; anything unproved keeps the wide
            // table join.
            let narrowed = origin
                .as_ref()
                .filter(|_| instance.is_none())
                .and_then(|o| idx.origin_targets(o, site, f.file, &slots));
            let mut direct = Vec::new();
            if let Some(decl) = exact {
                if let Some(ids) =
                    stored.get(&(owner, decl, site.field.as_str(), site.index))
                {
                    direct.extend(ids.iter().copied());
                }
                match &narrowed {
                    Some(ids) => direct.extend(ids.iter().copied()),
                    None => {
                        for id in slots.targets(owner, decl, &site.field, site.index) {
                            push_unique(&mut direct, *id);
                        }
                    }
                }
                if let Some(id) = idx.local_target(f.file, cf, site)
                    && direct.contains(&id)
                {
                    direct.retain(|d| *d == id);
                }
            } else {
                for (file, agg) in &recv.aggs {
                    if let Some(ids) = stored.get(&(
                        *file,
                        agg.decl_byte,
                        site.field.as_str(),
                        site.index,
                    )) {
                        for id in ids {
                            push_unique(&mut direct, *id);
                        }
                    }
                }
                if let Some(ids) = &narrowed {
                    direct.extend(ids.iter().copied());
                } else {
                    for (file, agg) in &recv.aggs {
                        for id in
                            slots.targets(*file, agg.decl_byte, &site.field, site.index)
                        {
                            push_unique(&mut direct, *id);
                        }
                    }
                }
            }
            if direct.is_empty() {
                continue;
            }
            out.push(FieldSite {
                file: instance
                    .and_then(|src| graph.callables.get(&src).map(|n| n.file))
                    .unwrap_or(f.file),
                instance_src: instance,
                site_byte: site.site_byte,
                site_line: site.site_line,
                name: &site.field,
                direct,
                container: Vec::new(),
                macro_name: site.macro_name.as_deref(),
            });
        }
    }
}

/// One exact aggregate field slot: a scalar member, or one element of an
/// array member.
type SlotKey<'a> = (FileId, u32, &'a str, Option<u32>);

fn push_unique(ids: &mut Vec<CallableId>, id: CallableId) {
    if !ids.contains(&id) {
        ids.push(id);
    }
}

/// `p->f` names the aggregate one `->` dereferences; `p.f` names a value
/// of it. `T **` is not a field receiver through a single `->`.
fn fits_arrow(arrow: bool, stars: u32) -> bool {
    stars == u32::from(arrow)
}

impl<'a> Idx<'a> {
    /// Join on the *resolved callee* and formal position, never on a shared
    /// parameter name or signature. Only retain incoming edges to functions
    /// that actually call one of their parameters.
    fn collect_callbacks<'s>(
        &self,
        graph: &Graph,
        facts: &'s [FileFacts],
        out: &mut Vec<CallbackSite<'s>>,
    ) {
        let mut by_decl = HashMap::new();
        for f in facts {
            if let Some(cf) = f.c_indirect.as_deref() {
                for s in &cf.callback_sites {
                    by_decl
                        .entry((f.file, s.owner_byte))
                        .or_insert_with(Vec::new)
                        .push(s);
                }
            }
        }
        if by_decl.is_empty() {
            return;
        }
        let mut targets = HashMap::new();
        let mut sites = Vec::new();
        let mut owners = HashSet::new();
        for n in graph.callables.values() {
            if n.language != "c"
                || n.synthetic
                || n.kind != CallableKind::Function
                || n.attributes.iter().any(|a| a == "macro")
            {
                continue;
            }
            if let Some(invocations) = by_decl.remove(&(n.file, n.start_byte)) {
                owners.insert(n.id);
                for s in invocations {
                    targets
                        .entry((n.id, s.position))
                        .or_insert_with(HashSet::new);
                    sites.push((n, s));
                }
            }
        }
        let mut incoming = HashMap::new();
        for e in &graph.edges {
            if e.via != Via::Direct || !owners.contains(&e.dst) {
                continue;
            }
            let from_macro = e.resolver.as_str() == "c-macro-body";
            if !from_macro && e.confidence != Confidence::High {
                continue;
            }
            let dst = &graph.callables[&e.dst];
            let key = (
                graph.callables[&e.src].file,
                e.site_byte,
                dst.simple_name.as_str(),
                from_macro,
            );
            incoming
                .entry(key)
                .and_modify(|id: &mut Option<CallableId>| {
                    if *id != Some(e.dst) {
                        *id = None;
                    }
                })
                .or_insert(Some(e.dst));
        }
        for f in facts {
            let (Some(cf), Some(defs)) =
                (f.c_indirect.as_deref(), self.defs.get(&f.file))
            else {
                continue;
            };
            // A prototype without a definition can still be a graph node.
            // Only index bodies in files that actually supply candidates.
            let mut bodies: Option<HashSet<u32>> = None;
            for a in &cf.callback_args {
                let key = (f.file, a.site_byte, a.callee.as_str(), a.from_macro);
                if let Some(&Some(owner)) = incoming.get(&key)
                    && let Some(slot) = targets.get_mut(&(owner, a.position))
                    && let Some([id]) = defs.get(a.value.as_str()).map(Vec::as_slice)
                    && bodies
                        .get_or_insert_with(|| {
                            f.definitions
                                .iter()
                                .filter(|d| d.has_body)
                                .map(|d| d.start_byte)
                                .collect()
                        })
                        .contains(&graph.callables[id].start_byte)
                {
                    slot.insert(*id);
                }
            }
        }
        for (owner, s) in sites {
            let bound = &targets[&(owner.id, s.position)];
            if !bound.is_empty() {
                out.push(CallbackSite {
                    src: owner.id,
                    file: owner.file,
                    site_line: s.site_line,
                    site_byte: s.site_byte,
                    name: &s.name,
                    targets: bound.iter().copied().collect(),
                });
            }
        }
    }

    /// Resolve a store's root receiver, walk its typed member projection
    /// (`e->normal.enc`) and the exact callable member after it.
    fn store_slot(
        &mut self,
        file: FileId,
        recv: &CTypeRef,
        projection: &[(String, bool)],
        arrow: bool,
        field: &str,
    ) -> Option<(FileId, u32, &'a CMember)> {
        if projection.len() > 8 {
            return None;
        }
        let closure = self.closure(file);
        let mut ty = self.resolve(recv, file, &closure, 0)?;
        for (name, step_arrow) in projection {
            if !fits_arrow(*step_arrow, ty.stars) {
                return None;
            }
            let (owner, _decl_byte, member) = self.member_definition(&ty.aggs, name)?;
            // The member's own type is resolved where it is declared.
            let oclosure = self.closure(owner);
            ty = self.resolve(&member.ty, owner, &oclosure, 0)?;
        }
        if !fits_arrow(arrow, ty.stars) {
            return None;
        }
        let (owner, decl_byte, member) = self.member_definition(&ty.aggs, field)?;
        let mclosure = self.closure(owner);
        self.callable_member(&member.ty, member.function_pointer, &mclosure)
            .then_some((owner, decl_byte, member))
    }

    /// The one function a store's RHS names in the store file.
    fn value_target(&self, file: FileId, value: &str) -> Option<CallableId> {
        let [id] = self.defs.get(&file)?.get(value)?.as_slice() else {
            return None;
        };
        Some(*id)
    }

    /// Every field store of the run, with the file it sits in.
    fn stores(&self) -> Vec<(FileId, &'a cgg_core::indirect_c::CFieldStore)> {
        let mut out = Vec::new();
        for f in self.facts {
            let Some(cf) = f.c_indirect.as_deref() else {
                continue;
            };
            for s in &cf.stores {
                out.push((f.file, s));
            }
        }
        out
    }

    /// The files `file` includes, itself included. Quoted includes only;
    /// the fruits of the tree are already on disk.
    fn closure(&mut self, file: FileId) -> HashSet<FileId> {
        if let Some(c) = self.closures.get(&file) {
            return c.clone();
        }
        let mut seen = HashSet::from([file]);
        let mut todo = vec![file];
        while let Some(cur) = todo.pop() {
            let Some(f) = self.by_file.get(&cur).copied() else {
                continue;
            };
            for imp in &f.imports {
                if imp.kind != "include" {
                    continue;
                }
                let Some(target) = self.include_target(f.file, &imp.path) else {
                    continue;
                };
                if seen.insert(target) {
                    todo.push(target);
                }
            }
        }
        self.closures.insert(file, seen.clone());
        seen
    }

    fn include_target(&self, from: FileId, path: &str) -> Option<FileId> {
        let f = self.by_file.get(&from)?;
        if let Some(dir) = f.path.parent()
            && let Some(id) = self.paths.get(dir.join(path).as_path())
        {
            return Some(*id);
        }
        // An include written for a -I root: match the tail on component
        // boundaries, but only when exactly one file fits.
        let name = Path::new(path).file_name()?.to_str()?;
        let mut found = self.by_name.get(name)?.iter().filter(|(_, p)| {
            p.to_str()
                .map(|s| {
                    s == path
                        || s.strip_suffix(path).is_some_and(|pre| pre.ends_with('/'))
                })
                .unwrap_or(false)
        });
        let first = found.next()?;
        if found.next().is_some() {
            return None;
        }
        Some(first.0)
    }

    fn resolve(
        &self,
        ty: &CTypeRef,
        origin: FileId,
        closure: &HashSet<FileId>,
        depth: u8,
    ) -> Option<Resolved<'a>> {
        if depth > 8 {
            return None;
        }
        match &ty.base {
            CTypeBase::Other => None,
            CTypeBase::Anon(byte) => {
                let agg = *self.anon.get(&(origin, *byte))?;
                Some(Resolved {
                    aggs: vec![(origin, agg)],
                    stars: u32::from(ty.stars),
                })
            }
            CTypeBase::Tag { name, .. } => {
                let aggs: Vec<_> = self
                    .tag
                    .get(name.as_str())?
                    .iter()
                    .filter(|(f, _)| closure.contains(f))
                    .copied()
                    .collect();
                if aggs.is_empty() {
                    return None;
                }
                Some(Resolved {
                    aggs,
                    stars: u32::from(ty.stars),
                })
            }
            CTypeBase::Alias(name) => {
                let entries: Vec<_> = self
                    .typedefs
                    .get(name.as_str())?
                    .iter()
                    .filter(|(f, _)| closure.contains(f))
                    .copied()
                    .collect();
                // Two visible definitions that disagree are a guess.
                let first = *entries.first()?;
                if entries.iter().any(|(_, t)| t.target != first.1.target) {
                    return None;
                }
                let sub = self.resolve(&first.1.target, first.0, closure, depth + 1)?;
                Some(Resolved {
                    aggs: sub.aggs,
                    stars: u32::from(ty.stars).saturating_add(sub.stars),
                })
            }
        }
    }

    /// Resolve one site's receiver expression to the declarations and
    /// pointer depth the callback member is read from: the lexical root,
    /// then an optional projected member under its own operator.
    fn site_receiver(
        &mut self,
        site: &CFieldSite,
        file: FileId,
        closure: &HashSet<FileId>,
    ) -> Option<Resolved<'a>> {
        let root = self.resolve(&site.recv, file, closure, 0)?;
        let Some((member, arrow)) = &site.projection else {
            return Some(Resolved {
                aggs: root.aggs,
                stars: root.stars + u32::from(site.address_of),
            });
        };
        if !fits_arrow(*arrow, root.stars) {
            return None;
        }
        let (owner, _decl_byte, projected) =
            self.member_definition(&root.aggs, member)?;
        let ty = if site.address_of {
            projected.ty.pointed()
        } else {
            projected.ty.clone()
        };
        // The member's type is resolved where it is declared, not where
        // the invocation happens to sit.
        let oclosure = self.closure(owner);
        self.resolve(&ty, owner, &oclosure, 0)
    }

    /// The unique member `name` on the resolved declarations, if they
    /// agree on its type. Missing members are skipped, so unrelated
    /// declarations can still pool.
    fn member(
        &self,
        aggs: &[(FileId, &'a CAggregate)],
        name: &str,
    ) -> Option<&'a CMember> {
        let mut found: Option<&'a CMember> = None;
        for (_, agg) in aggs {
            let Some(m) = agg.member(name) else {
                continue;
            };
            match found {
                None => found = Some(m),
                Some(f) if f.ty != m.ty || f.function_pointer != m.function_pointer => {
                    return None;
                }
                Some(_) => {}
            }
        }
        found
    }

    /// The member on exactly one aggregate *definition*: forward
    /// declarations carry no members and are skipped, while two visible
    /// definitions abstain even when their member happens to agree. The
    /// declaration byte is the exact join key.
    fn member_definition(
        &self,
        aggs: &[(FileId, &'a CAggregate)],
        name: &str,
    ) -> Option<(FileId, u32, &'a CMember)> {
        let mut defs = aggs.iter().filter(|(_, agg)| !agg.members.is_empty());
        let (file, agg) = defs.next()?;
        if defs.next().is_some() {
            return None;
        }
        Some((*file, agg.decl_byte, agg.member(name)?))
    }

    /// The member is exactly a callable: a directly declared function
    /// pointer, or a typedef chain ending in a function type with one
    /// pointer level overall. An object pointer is not enough.
    fn callable_member(
        &self,
        ty: &CTypeRef,
        function_pointer: bool,
        closure: &HashSet<FileId>,
    ) -> bool {
        if function_pointer {
            // One or more pointer levels: the outermost is the member's
            // own pointer-to-function, any extra levels are its pointer
            // return type (`const char *(*f)(...)`). A pointer *to* a
            // pointer is not a function and keeps `function_pointer`
            // false.
            return ty.stars >= 1;
        }
        matches!(self.callable_base(ty, closure, 0), Some((true, 1)))
    }

    /// Follow typedefs to the declared base, summing pointer levels.
    /// `Some((is_function_type, stars))`; `None` on a missing, ununique or
    /// disagreeing alias.
    fn callable_base(
        &self,
        ty: &CTypeRef,
        closure: &HashSet<FileId>,
        depth: u8,
    ) -> Option<(bool, u32)> {
        if depth > 8 {
            return None;
        }
        let CTypeBase::Alias(name) = &ty.base else {
            return Some((false, u32::from(ty.stars)));
        };
        let visible: Vec<_> = self
            .typedefs
            .get(name.as_str())?
            .iter()
            .filter(|(f, _)| closure.contains(f))
            .copied()
            .collect();
        let first = *visible.first()?;
        if visible
            .iter()
            .any(|(_, t)| t.target != first.1.target || t.callable != first.1.callable)
        {
            return None;
        }
        let stars = u32::from(ty.stars).saturating_add(u32::from(first.1.target.stars));
        if first.1.callable {
            return Some((true, stars));
        }
        self.callable_base(
            &CTypeRef {
                base: first.1.target.base.clone(),
                stars: ty.stars.saturating_add(first.1.target.stars),
            },
            closure,
            depth + 1,
        )
    }
}
