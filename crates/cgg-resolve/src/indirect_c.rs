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
//! * the field must be declared as a callable member (pointer or
//!   function-typedef) of the resolved aggregate;
//! * the stored value resolves to exactly one function definition in the
//!   store's own file, and is not shadowed by a local at the store.
//!
//! Every direct candidate is emitted on the call's [`FieldSite`]; caps,
//! tags and edge emission are the caller's. Nothing here reads the flag.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use cgg_core::indirect_c::{CAggregate, CTypeBase, CTypeRef, CTypedef};
use cgg_core::{CallableId, CallableKind, FileFacts, FileId, Graph};

use crate::indirect::FieldSite;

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

/// Push one candidate site per call that resolves to at least one
/// function stored on the same aggregate and field.
pub(crate) fn collect<'a>(
    graph: &Graph,
    facts: &'a [FileFacts],
    out: &mut Vec<FieldSite<'a>>,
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

    // Validate every store once, into an index keyed by the exact
    // aggregate declaration and field it stores on. A site then only
    // looks its own declaration keys up, instead of re-resolving every
    // store's type, member and target per call.
    let stores = idx.stores();
    let mut stored: HashMap<(FileId, u32, &str), Vec<CallableId>> = HashMap::new();
    for (sfile, store) in &stores {
        if store.shadowed {
            continue;
        }
        let sclosure = idx.closure(*sfile);
        let Some(store_ty) = idx.resolve(&store.recv, *sfile, &sclosure, 0) else {
            continue;
        };
        if !fits_arrow(store.arrow, store_ty.stars) {
            continue;
        }
        let Some(member) = idx.member(&store_ty.aggs, &store.field) else {
            continue;
        };
        if !idx.callable_type(&member.ty, &sclosure, 0) {
            continue;
        }
        let Some(ids) = idx
            .defs
            .get(sfile)
            .and_then(|m| m.get(store.value.as_str()))
        else {
            continue;
        };
        if ids.len() != 1 {
            continue;
        }
        for (afile, agg) in &store_ty.aggs {
            let e = stored
                .entry((*afile, agg.decl_byte, store.field.as_str()))
                .or_default();
            if !e.contains(&ids[0]) {
                e.push(ids[0]);
            }
        }
    }

    for f in facts {
        let Some(cf) = f.c_indirect.as_deref() else {
            continue;
        };
        let closure = idx.closure(f.file);
        for site in &cf.sites {
            let Some(site_ty) = idx.resolve(&site.recv, f.file, &closure, 0) else {
                continue;
            };
            if !fits_arrow(site.arrow, site_ty.stars) {
                continue;
            }
            let Some(member) = idx.member(&site_ty.aggs, &site.field) else {
                continue;
            };
            if !idx.callable_type(&member.ty, &closure, 0) {
                continue;
            }
            let mut direct: Vec<CallableId> = Vec::new();
            for (afile, agg) in &site_ty.aggs {
                if let Some(ids) =
                    stored.get(&(*afile, agg.decl_byte, site.field.as_str()))
                {
                    for id in ids {
                        if !direct.contains(id) {
                            direct.push(*id);
                        }
                    }
                }
            }
            if direct.is_empty() {
                continue;
            }
            out.push(FieldSite {
                file: f.file,
                site_byte: site.site_byte,
                site_line: site.site_line,
                name: &site.field,
                direct,
                container: Vec::new(),
            });
        }
    }
}

/// A member found on each resolved declaration; refs keep the entry alive
/// for its type.
struct MemberRef {
    ty: CTypeRef,
}

/// `p->f` names the aggregate one `->` dereferences; `p.f` names a value
/// of it. `T **` is not a field receiver through a single `->`.
fn fits_arrow(arrow: bool, stars: u32) -> bool {
    stars == u32::from(arrow)
}

impl<'a> Idx<'a> {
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

    /// The unique member `name` on the resolved declarations, if they
    /// agree on its type.
    fn member(&self, aggs: &[(FileId, &CAggregate)], name: &str) -> Option<MemberRef> {
        let mut found: Option<MemberRef> = None;
        for (_, agg) in aggs {
            let Some(m) = agg.member(name) else {
                continue;
            };
            match &found {
                None => found = Some(MemberRef { ty: m.ty.clone() }),
                Some(f) if f.ty != m.ty => return None,
                Some(_) => {}
            }
        }
        found
    }

    /// The member's declared type can hold a function: a pointer, or a
    /// typedef chain ending in a function type.
    fn callable_type(&self, ty: &CTypeRef, closure: &HashSet<FileId>, depth: u8) -> bool {
        if ty.stars > 0 {
            return true;
        }
        if depth > 8 {
            return false;
        }
        if let CTypeBase::Alias(name) = &ty.base
            && let Some(entries) = self.typedefs.get(name.as_str())
        {
            let visible: Vec<_> = entries
                .iter()
                .filter(|(f, _)| closure.contains(f))
                .copied()
                .collect();
            if visible.iter().any(|(_, t)| t.callable) {
                return true;
            }
            return visible
                .first()
                .is_some_and(|(_, t)| self.callable_type(&t.target, closure, depth + 1));
        }
        false
    }
}
