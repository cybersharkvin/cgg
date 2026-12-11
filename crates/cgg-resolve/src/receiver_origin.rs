//! Receiver-origin narrowing for projected field calls.
//!
//! `parser->m_internalEncoding->scanners[0](…)` only runs what
//! `m_internalEncoding` points at. When every *write* to that field is a
//! bare accessor call (`parser->m_internalEncoding =
//! XmlGetInternalEncodingNS()`), and the accessor's whole body is
//! `return &object.member;`, the receiver can only be that object's
//! `member`. This module joins those facts so the table pass reads one
//! object's slot instead of every table of the member's type.
//!
//! The join is only taken when the whole chain is closed:
//!
//! * the containing aggregate is *private to the call's translation
//!   unit* — defined in that same file, and that file is not included by
//!   any other analyzed file. A public header could be written by a TU
//!   outside the run, and an absent write there is not a proof.
//! * every write of the field is a `=` of a bare call to one accessor this
//!   run defines; an alias write (`p->f = other`, `p->f |= x`), an
//!   initializer value, or an address escape (`&p->f`) keeps the
//!   candidates;
//! * a local callable of the callee's name does not shadow it;
//! * the accessor is an exact `return &object.member;` whose own guard the
//!   profile proves; a missing include, builder, object, duplicate name or
//!   slot keeps the candidates.
//!
//! Anything unproved returns `None`, and the caller falls back to the
//! existing, wider join. The include's paste builders (`NS`/`ns`) are
//! expanded from the facts extraction recorded, so an accessor included
//! twice under different prefixes stays two instantiations; an opaque or
//! undecided directive at the site is not silently skipped.

use std::collections::{HashMap, HashSet};

use cgg_core::facts::TemplateGate;
use cgg_core::indirect_c::{CAggregate, CInitDecl, CInitItem, CTypeRef};
use cgg_core::{CallableId, FileId};

use super::table_slots::TableSlots;
use super::{Idx, fits_arrow, push_unique};

/// One accessor instantiation: the object member it hands out.
struct GetterOrigin<'a> {
    /// The translation unit the instantiation belongs to; its (usually
    /// static) object is resolved in that TU's closure.
    includer: FileId,
    /// Physical definition, before a template include gives it its name.
    definition: (FileId, u32),
    file_local: bool,
    object: String,
    member: &'a str,
    uncertain: bool,
}

/// One write of a field. `callee` is `None` for a write that is not a
/// bare accessor call.
type Write<'a> = (Option<&'a str>, bool);

/// Everything the narrowing index keeps for a run.
pub(super) struct Origin<'a> {
    /// Expanded accessor name to what it can return.
    getters: HashMap<String, Vec<GetterOrigin<'a>>>,
    /// Names bound by more than one distinct instantiation.
    ambiguous: HashSet<String>,
    /// Visible prototypes are required when a getter belongs to another TU.
    declarations: HashMap<FileId, HashSet<&'a str>>,
    /// `(file, name)` to the initialized object, `None` for a duplicate.
    objects: HashMap<(FileId, &'a str), Option<&'a CInitDecl>>,
    /// Field slot to the writes made to it.
    writes: HashMap<(FileId, u32, &'a str), Vec<Write<'a>>>,
    /// Field slots whose address escaped.
    escapes: HashSet<(FileId, u32, &'a str)>,
    /// `(file, field)` written through a receiver whose type was unknown.
    untyped: HashSet<(FileId, &'a str)>,
    /// `(file, owner file, owner decl)` written as a whole object.
    whole: HashSet<(FileId, FileId, u32)>,
    /// Files some other file includes.
    included: HashSet<FileId>,
    /// Include site to the builders in effect there, `None` unknown.
    builders: HashMap<(FileId, u32), HashMap<&'a str, Option<(&'a str, &'a str)>>>,
}

/// Build the run's narrowing index. `None` when no file carries getters.
pub(super) fn build<'a>(idx: &mut Idx<'a>) -> Option<Origin<'a>> {
    let has_getters = idx.facts.iter().any(|f| {
        f.c_indirect
            .as_deref()
            .is_some_and(|c| !c.getters.is_empty())
    });
    if !has_getters {
        return None;
    }
    let mut out = Origin {
        getters: HashMap::new(),
        ambiguous: HashSet::new(),
        declarations: HashMap::new(),
        objects: HashMap::new(),
        writes: HashMap::new(),
        escapes: HashSet::new(),
        untyped: HashSet::new(),
        whole: HashSet::new(),
        included: HashSet::new(),
        builders: HashMap::new(),
    };

    // The files a TU cannot write through a public definition.
    for f in idx.facts {
        for imp in &f.imports {
            if imp.kind == "include"
                && let Some(target) = idx.include_target(f.file, &imp.path)
            {
                out.included.insert(target);
            }
        }
    }

    // Every write and escape of a projected field, by exact slot.
    for f in idx.facts {
        let Some(cf) = f.c_indirect.as_deref() else {
            continue;
        };
        for s in &cf.call_stores {
            if let Some((owner, decl, _)) =
                idx.projection_slot(f.file, &s.recv, s.arrow, &s.field)
            {
                out.writes
                    .entry((owner, decl, s.field.as_str()))
                    .or_default()
                    .push((s.callee.as_deref(), s.uncertain));
            }
        }
        for e in &cf.escapes {
            if let Some((owner, decl, _)) =
                idx.projection_slot(f.file, &e.recv, e.arrow, &e.field)
            {
                out.escapes.insert((owner, decl, e.field.as_str()));
            }
        }
        // A non-bare receiver (`(*p).f`, `p[i].f`, `make()->f`) is a write
        // or an escape; without its type only the field name is known.
        for h in &cf.hazards {
            let slot = h
                .recv
                .as_ref()
                .and_then(|recv| idx.projection_slot(f.file, recv, false, &h.field));
            match slot {
                Some((owner, decl, field)) => {
                    out.writes
                        .entry((owner, decl, field))
                        .or_default()
                        .push((None, false));
                }
                None => {
                    out.untyped.insert((f.file, h.field.as_str()));
                }
            }
        }
        for w in &cf.whole_writes {
            if let Some((owner, decl)) = idx.whole_slot(f.file, &w.recv) {
                out.whole.insert((f.file, owner, decl));
            }
        }
        for d in &cf.initializers {
            if d.name.is_empty() || d.local {
                continue;
            }
            match out.objects.entry((f.file, d.name.as_str())) {
                std::collections::hash_map::Entry::Vacant(v) => {
                    v.insert(Some(d));
                }
                std::collections::hash_map::Entry::Occupied(mut o) => {
                    o.insert(None);
                }
            }
        }
    }
    note_initializer_writes(idx, &mut out);

    // Instantiations. An include site supplies each builder's prefix and
    // suffix; a template included without one does not instantiate it.
    let mut by_path = HashMap::new();
    for f in idx.facts {
        by_path.insert(f.path.clone(), f.file);
    }
    for inc in idx.facts {
        if inc.template_includes.is_empty() {
            continue;
        }
        let Some(cf) = inc.c_indirect.as_deref() else {
            continue;
        };
        let dir = inc.path.parent().unwrap_or(std::path::Path::new(""));
        for site in &inc.template_includes {
            let Some(tpl) = by_path
                .get(&dir.join(&site.path))
                .copied()
                .and_then(|id| idx.by_file.get(&id).copied())
            else {
                continue;
            };
            let Some(tcf) = tpl.c_indirect.as_deref() else {
                continue;
            };
            if tcf.getters.is_empty() {
                continue;
            }
            let Some(certain) = cf.include_active.get(&site.site_byte) else {
                continue;
            };
            let builders = out.builders.entry((inc.file, site.site_byte)).or_default();
            for b in &cf.include_builders {
                if b.site_byte == site.site_byte {
                    builders.insert(
                        b.name.as_str(),
                        (!b.unknown).then(|| (b.prefix.as_str(), b.suffix.as_str())),
                    );
                }
            }
            let defined = cf.include_defined.get(&site.site_byte);
            let undefined = cf.include_undefined.get(&site.site_byte);
            for getter in &tcf.getters {
                let gate = gate_decision(
                    &getter.gates,
                    defined.map(Vec::as_slice).unwrap_or_default(),
                    undefined.map(Vec::as_slice).unwrap_or_default(),
                );
                if gate == Some(false) {
                    continue;
                }
                let name = expand(builders, getter.name_builder.as_deref(), &getter.name);
                let object =
                    expand(builders, getter.object_builder.as_deref(), &getter.object);
                let (Some(name), Some(object)) = (name, object) else {
                    out.ambiguous.insert(getter.name.clone());
                    continue;
                };
                // The include site or the template's own profile must prove
                // every arm enclosing the definition; `uncertain` alone no
                // longer carries the outer configuration.
                let outer_ok = gate == Some(true) || getter.outer_certain;
                let entry = GetterOrigin {
                    includer: inc.file,
                    definition: (tpl.file, getter.site_byte),
                    file_local: getter.file_local,
                    object,
                    member: getter.member.as_str(),
                    uncertain: getter.uncertain || !*certain || !outer_ok,
                };
                let list = out.getters.entry(name.clone()).or_default();
                match list.iter_mut().find(|g| {
                    g.includer == entry.includer
                        && g.definition == entry.definition
                        && g.object == entry.object
                        && g.member == entry.member
                }) {
                    Some(same) => same.uncertain |= entry.uncertain,
                    None => {
                        // Two distinct instantiations under one name are
                        // not one binding.
                        if !list.is_empty() {
                            out.ambiguous.insert(name);
                        }
                        list.push(entry);
                    }
                }
            }
        }
    }

    // A standalone body must have one meaning too: never let input order
    // choose between two getters (including a same-named included body).
    for f in idx.facts {
        let Some(cf) = f.c_indirect.as_deref() else {
            continue;
        };
        for getter in &cf.getters {
            if getter.name_builder.is_some() || out.included.contains(&f.file) {
                continue;
            }
            if getter.object_builder.is_some() {
                out.ambiguous.insert(getter.name.clone());
                continue;
            }
            let list = out.getters.entry(getter.name.clone()).or_default();
            if !list.is_empty() {
                out.ambiguous.insert(getter.name.clone());
            } else {
                list.push(GetterOrigin {
                    includer: f.file,
                    definition: (f.file, getter.site_byte),
                    file_local: getter.file_local,
                    object: getter.object.clone(),
                    member: getter.member.as_str(),
                    uncertain: getter.uncertain || !getter.outer_certain,
                });
            }
        }
    }
    // A second, unsupported function body is still a competing definition;
    // inspecting just successfully decoded return statements would miss it.
    for f in idx.facts.iter().filter(|f| f.language == "c") {
        for def in &f.definitions {
            let Some(origins) = out.getters.get(&def.simple_name) else {
                continue;
            };
            if def.has_body {
                if !origins
                    .iter()
                    .any(|g| g.definition == (f.file, def.start_byte))
                {
                    out.ambiguous.insert(def.simple_name.clone());
                }
            } else {
                out.declarations
                    .entry(f.file)
                    .or_default()
                    .insert(&def.simple_name);
            }
        }
    }
    Some(out)
}

/// Whether the include site's own macros select the definition's arms.
/// `None` when neither the site nor anything it defines decides.
fn gate_decision(
    gates: &[TemplateGate],
    defined: &[String],
    undefined: &[String],
) -> Option<bool> {
    let mut unknown = false;
    for g in gates {
        let has = |list: &[String]| list.iter().any(|n| *n == g.name);
        let state = if g.expr {
            match g.name.as_str() {
                "0" => Some(false),
                "1" => Some(true),
                _ if has(undefined) => Some(false),
                _ => None,
            }
        } else if has(defined) {
            Some(true)
        } else if has(undefined) {
            Some(false)
        } else {
            None
        };
        match state.map(|s| s != g.negated) {
            Some(false) => return Some(false),
            Some(true) => {}
            None => unknown = true,
        }
    }
    if unknown { None } else { Some(true) }
}

/// `BUILDER(ident)` with the builder in effect at the site; a plain name
/// is itself. `None` when the builder is absent or was not readable.
fn expand(
    builders: &HashMap<&str, Option<(&str, &str)>>,
    builder: Option<&str>,
    ident: &str,
) -> Option<String> {
    let Some(builder) = builder else {
        return Some(ident.to_string());
    };
    let (prefix, suffix) = builders.get(builder)?.as_ref()?;
    let out = format!("{prefix}{ident}{suffix}");
    out.bytes()
        .next()
        .is_some_and(|b| b == b'_' || b.is_ascii_alphabetic())
        .then_some(out)
        .filter(|s| s.bytes().all(|b| b == b'_' || b.is_ascii_alphanumeric()))
}

/// Record the fields a file-scope initializer writes. An initializer is a
/// value source no assignment statement covers.
fn note_initializer_writes<'a>(idx: &mut Idx<'a>, out: &mut Origin<'a>) {
    for f in idx.facts {
        let Some(cf) = f.c_indirect.as_deref() else {
            continue;
        };
        for decl in &cf.initializers {
            let closure = idx.closure(f.file);
            let Some(ty) = idx.resolve(&decl.recv, f.file, &closure, 0) else {
                continue;
            };
            let Some((ofile, agg)) = one_definition(&ty.aggs) else {
                continue;
            };
            let mut touched = Vec::new();
            init_writes(idx, ofile, &decl.items, agg, &mut touched, 0);
            for name in touched {
                out.writes
                    .entry((ofile, agg.decl_byte, name))
                    .or_default()
                    .push((None, false));
            }
        }
    }
}

/// The member names an initializer value places, positionally or by
/// designator.
fn init_writes<'a>(
    idx: &mut Idx<'a>,
    file: FileId,
    items: &'a [CInitItem],
    agg: &'a CAggregate,
    out: &mut Vec<&'a str>,
    depth: u8,
) {
    if depth > 8 {
        return;
    }
    let mut cursor = 0usize;
    for item in items {
        match item {
            CInitItem::Field { name, value, .. } => {
                out.push(name.as_str());
                let Some(i) = agg.members.iter().position(|m| m.name == *name) else {
                    continue;
                };
                cursor = i + 1;
                if let CInitItem::List(inner) = value.as_ref() {
                    descend(idx, file, agg, i, inner, out, depth);
                }
            }
            CInitItem::Index { value, .. } => {
                if let Some(m) = agg.members.get(cursor) {
                    out.push(m.name.as_str());
                    if let CInitItem::List(inner) = value.as_ref() {
                        descend(idx, file, agg, cursor, inner, out, depth);
                    }
                }
            }
            CInitItem::List(inner) => {
                if let Some(m) = agg.members.get(cursor) {
                    out.push(m.name.as_str());
                    let i = cursor;
                    descend(idx, file, agg, i, inner, out, depth);
                }
                cursor += 1;
            }
            _ => {
                if let Some(m) = agg.members.get(cursor) {
                    out.push(m.name.as_str());
                }
                cursor += 1;
            }
        }
    }
}

fn descend<'a>(
    idx: &mut Idx<'a>,
    file: FileId,
    agg: &'a CAggregate,
    member: usize,
    inner: &'a [CInitItem],
    out: &mut Vec<&'a str>,
    depth: u8,
) {
    let Some(m) = agg.members.get(member) else {
        return;
    };
    let closure = idx.closure(file);
    let Some(ty) = idx.resolve(&m.ty, file, &closure, 0) else {
        return;
    };
    if let Some((_, nested)) = one_definition(&ty.aggs) {
        init_writes(idx, file, inner, nested, out, depth + 1);
    }
}

impl<'a> Idx<'a> {
    /// The exact member slot a receiver type and field name name, without
    /// requiring the member to be callable.
    fn projection_slot(
        &mut self,
        file: FileId,
        recv: &CTypeRef,
        arrow: bool,
        field: &'a str,
    ) -> Option<(FileId, u32, &'a str)> {
        let closure = self.closure(file);
        let ty = self.resolve(recv, file, &closure, 0)?;
        if !fits_arrow(arrow, ty.stars) {
            return None;
        }
        let (owner, decl, _) = self.member_definition(&ty.aggs, field)?;
        Some((owner, decl, field))
    }

    /// The owner aggregate a whole-object write names, if exactly one
    /// value aggregate of that type is in the TU.
    fn whole_slot(&mut self, file: FileId, recv: &CTypeRef) -> Option<(FileId, u32)> {
        let closure = self.closure(file);
        let ty = self.resolve(recv, file, &closure, 0)?;
        if ty.stars != 0 {
            return None;
        }
        let (owner, agg) = one_definition(&ty.aggs)?;
        Some((owner, agg.decl_byte))
    }

    /// The targets the site's receiver can run, or `None` when the origin
    /// is not closed and the caller must keep every candidate.
    pub(super) fn origin_targets(
        &mut self,
        origin: &Origin<'a>,
        site: &'a cgg_core::indirect_c::CFieldSite,
        file: FileId,
        slots: &TableSlots<'a>,
    ) -> Option<Vec<CallableId>> {
        let (member, arrow) = site.projection.as_ref()?;
        if site.address_of {
            return None;
        }
        // The projection member and its owner aggregate, from the root
        // receiver's own declared type.
        let root_closure = self.closure(file);
        let root = self.resolve(&site.recv, file, &root_closure, 0)?;
        if !fits_arrow(*arrow, root.stars) {
            return None;
        }
        let (owner, decl, m) = self.member_definition(&root.aggs, member)?;
        // A conditional layout may declare one member name twice; then
        // the source table alone does not say which member it is.
        let root_agg = root
            .aggs
            .iter()
            .find(|(f, a)| *f == owner && a.decl_byte == decl)
            .map(|(_, a)| *a)?;
        if m.array || unique_member(root_agg, member).is_none() {
            return None;
        }
        // The holder must be private to this translation unit.
        if owner != file || origin.included.contains(&owner) {
            return None;
        }
        let key = (owner, decl, member.as_str());
        if origin.escapes.contains(&key) {
            return None;
        }
        // A receiver whose type could not be read may write this field;
        // a whole-object write changes every field of the owner.
        if origin.untyped.contains(&(file, member.as_str())) {
            return None;
        }
        if origin.whole.contains(&(file, owner, decl)) {
            return None;
        }
        let writes = origin.writes.get(&key)?;
        if writes.is_empty() {
            return None;
        }
        let mut out = Vec::new();
        for (callee, uncertain) in writes {
            if *uncertain {
                return None;
            }
            let callee = (*callee)?;
            if origin.ambiguous.contains(callee) {
                return None;
            }
            let origins = origin.getters.get(callee)?;
            if origins.is_empty() {
                return None;
            }
            for g in origins {
                if g.uncertain
                    || (g.includer != file
                        && (g.file_local
                            || !root_closure.iter().any(|f| {
                                origin
                                    .declarations
                                    .get(f)
                                    .is_some_and(|names| names.contains(callee))
                            })))
                {
                    return None;
                }
                self.one_origin(origin, g, &m.ty, site, slots, &mut out)?;
            }
        }
        if out.is_empty() {
            return None;
        }
        Some(out)
    }

    /// Add the slot targets of one accessor's object.
    fn one_origin(
        &mut self,
        origin: &Origin<'a>,
        g: &GetterOrigin<'a>,
        field_type: &CTypeRef,
        site: &'a cgg_core::indirect_c::CFieldSite,
        slots: &TableSlots<'a>,
        out: &mut Vec<CallableId>,
    ) -> Option<()> {
        let closure = self.closure(g.includer);
        let mut found = None;
        for file in &closure {
            let Some(object) = origin.objects.get(&(*file, g.object.as_str())) else {
                continue;
            };
            let Some(d) = object else {
                return None;
            };
            if found.is_some() {
                return None;
            }
            found = Some((*file, d));
        }
        let (obj_file, decl) = found?;
        let oclosure = self.closure(obj_file);
        let obj_ty = self.resolve(&decl.recv, obj_file, &oclosure, 0)?;
        let (ofile, oagg) = one_definition(&obj_ty.aggs)?;
        let member = unique_member(oagg, g.member)?;
        let recv_ty = member.ty.pointed();
        if member.array || recv_ty != *field_type {
            return None;
        }
        let mclosure = self.closure(ofile);
        let ty = self.resolve(&recv_ty, ofile, &mclosure, 0)?;
        if !fits_arrow(site.arrow, ty.stars) {
            return None;
        }
        let (holder_file, holder_decl, hm) =
            self.member_definition(&ty.aggs, &site.field)?;
        let holder_agg = ty
            .aggs
            .iter()
            .find(|(f, a)| *f == holder_file && a.decl_byte == holder_decl)
            .map(|(_, a)| *a)?;
        if unique_member(holder_agg, &site.field).is_none() {
            return None;
        }
        if hm.array != site.array || (site.array && site.index.is_none()) {
            return None;
        }
        let hclosure = self.closure(holder_file);
        if !self.callable_member(&hm.ty, hm.function_pointer, &hclosure) {
            return None;
        }
        if !slots.object_complete(
            obj_file,
            decl.site_byte,
            holder_file,
            holder_decl,
            site.field.as_str(),
        ) {
            return None;
        }
        let path = [(g.member, None), (site.field.as_str(), site.index)];
        let targets = slots.object_targets(obj_file, decl.site_byte, &path);
        if targets.is_empty() {
            return None;
        }
        for id in targets {
            push_unique(out, *id);
        }
        Some(())
    }
}

/// The one member of that name; two declarations of it are a guess.
fn unique_member<'a>(
    agg: &'a CAggregate,
    name: &str,
) -> Option<&'a cgg_core::indirect_c::CMember> {
    let mut it = agg.members.iter().filter(|m| m.name == name);
    let m = it.next()?;
    it.next().is_none().then_some(m)
}

/// The single aggregate definition among resolved declarations.
fn one_definition<'a>(
    aggs: &[(FileId, &'a CAggregate)],
) -> Option<(FileId, &'a CAggregate)> {
    let mut defs = aggs.iter().filter(|(_, a)| !a.members.is_empty());
    let (file, agg) = defs.next()?;
    if defs.next().is_some() {
        return None;
    }
    Some((*file, agg))
}
