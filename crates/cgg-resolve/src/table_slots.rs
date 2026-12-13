//! Static initializer slots for the opt-in table pass (child of
//! [`super`], sharing its per-run indexes and lookups).
//!
//! A function-pointer table binds a call slot to a function without any
//! store statement: `static const ENCODING e = {{VTABLE, …}, …}` fills
//! `e.enc.scanners[0]`, `e.enc.nameMatchesAscii`, … at load time. Calls
//! written `enc->scanners[state](…)` run those functions. Extraction keeps
//! the declared type and the brace item tree (`CInitDecl`, macro lists
//! already expanded); this module walks the items against the declared
//! aggregate layout and registers one target set per exact slot.
//!
//! The registration identity is the declaration, not a name: the
//! aggregate definition's file and declaration byte, the member, and the
//! element index when the member is an array.
//!
//! Rules that keep it finite and honest:
//!
//! * a type follows typedefs to one visible aggregate *definition*; two
//!   definitions, disagreeing aliases or a pointer level drop the table
//!   (a pointer member is not a positional struct layout);
//! * positional items fill members/elements in order, a `.field` or
//!   `[index]` designator moves the cursor, and a brace list consumes
//!   exactly one slot — a list whose inner tail is unsupported therefore
//!   never re-aligns the members after it. A union takes one positional
//!   member, a designated one otherwise;
//! * a target is exactly one function definition in the table's file, or
//!   exactly one template instance keyed by that file and its expanded
//!   name.

use std::collections::{BTreeMap, HashMap, HashSet};

use cgg_core::{
    CallableId, FileId,
    indirect_c::{CAggregate, CInitDecl, CInitIndex, CInitItem, CMember, CTypeRef},
};
use cgg_lang::plugins::template_instances::TemplateLookup;

use super::Idx;

/// Targets per exact slot, by aggregate declaration, member and index.
/// The same slots are also kept per initialized object, so a proven
/// receiver origin can read one object instead of every table of a type.
#[derive(Default)]
pub(crate) struct TableSlots<'a> {
    sites: HashMap<(FileId, u32), HashMap<&'a str, MemberSlots>>,
    objects: HashMap<(FileId, u32), ObjSlots<'a>>,
}

#[derive(Default)]
struct ObjSlots<'a> {
    /// Every top-level item was placed.
    complete: bool,
    /// Array members whose element order stopped being known.
    truncated_arrays: HashSet<(FileId, u32, &'a str)>,
    /// Aggregates whose member order stopped being known.
    truncated_structs: HashSet<(FileId, u32)>,
    /// Targets by full member/index path from the object root.
    slots: HashMap<Vec<(&'a str, Option<u32>)>, Vec<CallableId>>,
}

#[derive(Default)]
struct MemberSlots {
    scalar: Vec<CallableId>,
    elems: BTreeMap<u32, Vec<CallableId>>,
}

impl<'a> TableSlots<'a> {
    /// Targets one initialized object materialized under `holder`.
    pub(crate) fn object_targets(
        &self,
        obj_file: FileId,
        obj_site: u32,
        path: &[(&'a str, Option<u32>)],
    ) -> &[CallableId] {
        self.objects
            .get(&(obj_file, obj_site))
            .and_then(|o| o.slots.get(path))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    /// The queried slot's position is known: the object root and the
    /// holder aggregate placed every item before it.
    pub(crate) fn object_complete(
        &self,
        obj_file: FileId,
        obj_site: u32,
        holder_file: FileId,
        holder_decl: u32,
        field: &str,
    ) -> bool {
        self.objects.get(&(obj_file, obj_site)).is_some_and(|o| {
            o.complete
                && !o.truncated_structs.contains(&(holder_file, holder_decl))
                && !o
                    .truncated_arrays
                    .contains(&(holder_file, holder_decl, field))
        })
    }

    /// Targets materialized at exactly this slot. `index` is `None` for a
    /// scalar member.
    pub(crate) fn targets(
        &self,
        agg_file: FileId,
        agg_decl: u32,
        field: &str,
        index: Option<u32>,
    ) -> &[CallableId] {
        let Some(m) = self
            .sites
            .get(&(agg_file, agg_decl))
            .and_then(|m| m.get(field))
        else {
            return &[];
        };
        match index {
            Some(i) => m.elems.get(&i).map(Vec::as_slice).unwrap_or_default(),
            None => &m.scalar,
        }
    }
}

/// The aggregate a slot call names, copied into every leaf type. The
/// path is the member/index chain from the initialized object, so two
/// subobjects of one type inside one initializer stay apart.
#[derive(Clone, Debug)]
struct Holder<'a> {
    file: FileId,
    decl: u32,
    field: &'a str,
    path: Vec<(&'a str, Option<u32>)>,
}

/// A resolved initializer destination.
enum Slot<'a> {
    Callable(Holder<'a>),
    Agg(Box<AggSlot<'a>>),
    Array(Box<ArraySlot<'a>>),
}

struct AggSlot<'a> {
    file: FileId,
    decl: u32,
    agg: &'a CAggregate,
    cursor: usize,
    union: bool,
    path: Vec<(&'a str, Option<u32>)>,
}

struct ArraySlot<'a> {
    elem: Slot<'a>,
    len: Option<u32>,
    cursor: u32,
    /// The member the array belongs to, for truncation reporting.
    holder: Option<Holder<'a>>,
}

impl<'a> Slot<'a> {
    fn copy(&self) -> Self {
        match self {
            Slot::Callable(h) => Slot::Callable(h.clone()),
            Slot::Agg(a) => Slot::Agg(Box::new(AggSlot {
                file: a.file,
                decl: a.decl,
                agg: a.agg,
                cursor: a.cursor,
                union: a.union,
                path: a.path.clone(),
            })),
            Slot::Array(a) => Slot::Array(Box::new(ArraySlot {
                elem: a.elem.copy(),
                len: a.len,
                cursor: a.cursor,
                holder: a.holder.clone(),
            })),
        }
    }

    fn holder(&self) -> Option<Holder<'a>> {
        match self {
            Slot::Callable(h) => Some(h.clone()),
            _ => None,
        }
    }
}

/// One slot the walker filled.
struct Filled<'a> {
    holder: Holder<'a>,
    index: Option<u32>,
    name: Option<&'a str>,
}

/// Build the run's slot table. Empty when no file carries initializers.
pub(crate) fn collect<'a>(
    idx: &mut Idx<'a>,
    aliases: &TemplateLookup,
    objects: bool,
) -> TableSlots<'a> {
    let facts: &'a [cgg_core::FileFacts] = idx.facts;
    let mut out = TableSlots::default();
    for file in facts {
        let Some(cf) = file.c_indirect.as_deref() else {
            continue;
        };
        for decl in &cf.initializers {
            if decl.local {
                continue;
            }
            let Some(walked) = walk_decl(idx, file.file, decl) else {
                continue;
            };
            let (filled, complete, truncated_arrays, truncated_structs) = walked;
            let mut object = if objects {
                let object = out.objects.entry((file.file, decl.site_byte)).or_default();
                object.complete = complete;
                object.truncated_arrays = truncated_arrays;
                object.truncated_structs = truncated_structs;
                Some(object)
            } else {
                None
            };
            // Within one initializer the last assignment to a slot wins,
            // including a null/unknown value. Different objects still union.
            let mut seen = HashSet::new();
            for f in filled.into_iter().rev() {
                if !seen.insert((
                    f.holder.file,
                    f.holder.decl,
                    f.holder.field,
                    f.index,
                    f.holder.path.clone(),
                )) {
                    continue;
                }
                let Some(id) = f
                    .name
                    .and_then(|name| resolve_target(idx, aliases, file.file, name))
                else {
                    continue;
                };
                let global = out
                    .sites
                    .entry((f.holder.file, f.holder.decl))
                    .or_default()
                    .entry(f.holder.field)
                    .or_default();
                match f.index {
                    Some(i) => {
                        let e = global.elems.entry(i).or_default();
                        if !e.contains(&id) {
                            e.push(id);
                        }
                    }
                    None => {
                        if !global.scalar.contains(&id) {
                            global.scalar.push(id);
                        }
                    }
                }
                if let Some(object) = &mut object {
                    let mut path = f.holder.path.clone();
                    match path.last_mut() {
                        Some(last) => last.1 = f.index,
                        None => path.push((f.holder.field, f.index)),
                    }
                    let local = object.slots.entry(path).or_default();
                    if !local.contains(&id) {
                        local.push(id);
                    }
                }
            }
        }
    }
    for m in out.sites.values_mut() {
        sort_slots(m);
    }
    for o in out.objects.values_mut() {
        for v in o.slots.values_mut() {
            v.sort_unstable();
        }
    }
    out
}

fn sort_slots<'x>(m: &mut HashMap<&'x str, MemberSlots>) {
    for s in m.values_mut() {
        s.scalar.sort_unstable();
        for v in s.elems.values_mut() {
            v.sort_unstable();
        }
    }
}

fn resolve_target(
    idx: &Idx<'_>,
    aliases: &TemplateLookup,
    file: FileId,
    name: &str,
) -> Option<CallableId> {
    // A template instance names a function that physically lives in the
    // template file; the lookup is keyed by the includer.
    idx.value_target(file, name)
        .or_else(|| aliases.get(file, name))
}

type Truncation<'a> = (
    Vec<Filled<'a>>,
    bool,
    HashSet<(FileId, u32, &'a str)>,
    HashSet<(FileId, u32)>,
);

/// Walk one initializer. `None` when the declared type is not a table
/// whose root can be laid out. The flags say which positions stayed
/// known.
fn walk_decl<'a>(
    idx: &mut Idx<'a>,
    file: FileId,
    decl: &'a CInitDecl,
) -> Option<Truncation<'a>> {
    let closure = idx.closure(file);
    let root = idx.slot_of(&decl.recv, file, &closure, &decl.dims, None, 0);
    let mut root = root?;
    let mut out = Vec::new();
    let mut complete = true;
    let mut arrays = HashSet::new();
    let mut structs = HashSet::new();
    {
        let mut walk = Walk {
            idx,
            out: &mut out,
            complete: &mut complete,
            arrays: &mut arrays,
            structs: &mut structs,
        };
        walk.list(&decl.items, &mut root);
    }
    Some((out, complete, arrays, structs))
}

struct Walk<'a, 'o> {
    idx: &'o mut Idx<'a>,
    out: &'o mut Vec<Filled<'a>>,
    complete: &'o mut bool,
    arrays: &'o mut HashSet<(FileId, u32, &'a str)>,
    structs: &'o mut HashSet<(FileId, u32)>,
}

impl<'a, 'o> Walk<'a, 'o> {
    /// Record that positions after the current one are no longer known.
    fn truncate(&mut self, slot: &Slot<'a>) {
        match slot {
            Slot::Array(a) => match &a.holder {
                Some(h) => {
                    self.arrays.insert((h.file, h.decl, h.field));
                }
                None => *self.complete = false,
            },
            Slot::Agg(a) => {
                self.structs.insert((a.file, a.decl));
            }
            Slot::Callable(_) => {}
        }
    }
}

/// The slot a member's type denotes: an array of the element, or a
/// callable, or an aggregate definition.
fn member_slot<'a>(
    idx: &mut Idx<'a>,
    m: &'a CMember,
    file: FileId,
    closure: &std::collections::HashSet<FileId>,
    holder: Holder<'a>,
    depth: u8,
) -> Option<Slot<'a>> {
    if let Some((first, rest)) = m.dims.split_first() {
        // An array member is indexed first; its element decides the slot.
        let elem = if rest.is_empty() {
            callable_member(idx, m, closure, holder.clone(), depth).or_else(|| {
                idx.slot_of(&m.ty, file, closure, &[], Some(holder.clone()), depth)
            })?
        } else {
            nested_array(idx, m, file, closure, holder.clone(), rest, depth)?
        };
        return Some(Slot::Array(Box::new(ArraySlot {
            elem,
            len: *first,
            cursor: 0,
            holder: Some(holder),
        })));
    }
    callable_member(idx, m, closure, holder.clone(), depth)
        .or_else(|| idx.slot_of(&m.ty, file, closure, &[], Some(holder.clone()), depth))
}

fn nested_array<'a>(
    idx: &mut Idx<'a>,
    m: &'a CMember,
    file: FileId,
    closure: &std::collections::HashSet<FileId>,
    holder: Holder<'a>,
    dims: &[Option<u32>],
    depth: u8,
) -> Option<Slot<'a>> {
    let (first, rest) = dims.split_first()?;
    let elem = if rest.is_empty() {
        callable_member(idx, m, closure, holder.clone(), depth).or_else(|| {
            idx.slot_of(&m.ty, file, closure, &[], Some(holder.clone()), depth)
        })?
    } else {
        nested_array(idx, m, file, closure, holder.clone(), rest, depth)?
    };
    Some(Slot::Array(Box::new(ArraySlot {
        elem,
        len: *first,
        cursor: 0,
        holder: Some(holder),
    })))
}

/// The member is a callable slot: a direct function pointer, or one
/// pointer level through callable typedefs.
fn callable_member<'a>(
    idx: &mut Idx<'a>,
    m: &'a CMember,
    closure: &std::collections::HashSet<FileId>,
    holder: Holder<'a>,
    depth: u8,
) -> Option<Slot<'a>> {
    if m.function_pointer && m.ty.stars == 1 {
        return Some(Slot::Callable(holder));
    }
    idx.callable_member_shared(&m.ty, m.function_pointer, closure, depth)
        .then_some(Slot::Callable(holder))
}

impl<'a> Idx<'a> {
    /// The slot a declared type denotes. Root use (`holder == None`) only
    /// accepts a value table; a pointer level is not laid out.
    fn slot_of(
        &mut self,
        ty: &CTypeRef,
        origin: FileId,
        closure: &std::collections::HashSet<FileId>,
        dims: &[Option<u32>],
        holder: Option<Holder<'a>>,
        depth: u8,
    ) -> Option<Slot<'a>> {
        if depth > 8 {
            return None;
        }
        if let Some((first, rest)) = dims.split_first() {
            let elem =
                self.slot_of(ty, origin, closure, rest, holder.clone(), depth + 1)?;
            return Some(Slot::Array(Box::new(ArraySlot {
                elem,
                len: *first,
                cursor: 0,
                holder,
            })));
        }
        let resolved = self.resolve(ty, origin, closure, depth)?;
        if resolved.stars > 0 {
            return None;
        }
        let (file, agg) = self.one_definition(&resolved.aggs)?;
        Some(Slot::Agg(Box::new(AggSlot {
            file,
            decl: agg.decl_byte,
            agg,
            cursor: 0,
            union: agg.union,
            path: holder.map(|h| h.path).unwrap_or_default(),
        })))
    }

    /// The single aggregate definition among the resolved declarations;
    /// forward declarations carry no members and are skipped.
    fn one_definition(
        &self,
        aggs: &[(FileId, &'a CAggregate)],
    ) -> Option<(FileId, &'a CAggregate)> {
        let mut defs = aggs.iter().filter(|(_, a)| !a.members.is_empty());
        let (file, agg) = defs.next()?;
        if defs.next().is_some() {
            return None;
        }
        Some((*file, agg))
    }

    /// [`super::Idx::callable_member`] takes a closure-free signature;
    /// this shim keeps the walk's shape.
    fn callable_member_shared(
        &self,
        ty: &CTypeRef,
        function_pointer: bool,
        closure: &std::collections::HashSet<FileId>,
        _depth: u8,
    ) -> bool {
        self.callable_member(ty, function_pointer, closure)
    }
}

impl<'a> Walk<'a, '_> {
    /// Place the items of one brace list, in order.
    fn list(&mut self, items: &'a [CInitItem], slot: &mut Slot<'a>) {
        let start = self.out.len();
        for item in items {
            match item {
                CInitItem::Field { name, value, .. } => {
                    let d = Designator::Field(name);
                    self.designated(slot, std::slice::from_ref(&d), value);
                }
                CInitItem::Index { index, value, .. } => match self.index(index) {
                    Some(i) => {
                        let d = Designator::Index(i);
                        self.designated(slot, std::slice::from_ref(&d), value);
                    }
                    // This designator may overwrite an earlier element.
                    // The next positional index is unknown as well.
                    None => {
                        self.out.truncate(start);
                        self.truncate(slot);
                        return;
                    }
                },
                CInitItem::List(inner) => {
                    if let Some(mut child) = self.at(slot) {
                        self.list(inner, &mut child);
                    }
                }
                other => {
                    let index = self.cursor(slot);
                    let in_bounds = match slot {
                        Slot::Array(a) => {
                            a.len.is_none_or(|l| index.is_some_and(|i| i < l))
                        }
                        _ => true,
                    };
                    if let Some(mut child) = self.at(slot)
                        && in_bounds
                    {
                        if !matches!(child, Slot::Callable(_)) {
                            // Brace elision fills leaves, not one whole
                            // member. Do not guess the next position.
                            self.truncate(slot);
                            return;
                        }
                        self.value(other, &mut child, index);
                    }
                }
            }
        }
    }

    /// Apply a designator chain from the current slot, then its value.
    /// The element index of a final `[i]` designator is the slot index.
    fn designated(
        &mut self,
        slot: &mut Slot<'a>,
        designators: &[Designator<'_>],
        value: &'a CInitItem,
    ) {
        let Some((mut target, index)) = self.descend(slot, designators) else {
            return;
        };
        self.value(value, &mut target, index);
    }

    /// Walk a designator chain from the value's own slot, moving each
    /// level's positional cursor. The last `[i]` is returned as the slot
    /// index; a `.field` makes it a scalar slot.
    fn descend(
        &mut self,
        slot: &mut Slot<'a>,
        designators: &[Designator<'_>],
    ) -> Option<(Slot<'a>, Option<u32>)> {
        let mut cur = slot.copy();
        let mut index = None;
        for d in designators {
            let next = match d {
                Designator::Field(name) => {
                    index = None;
                    let Slot::Agg(a) = &cur else {
                        return None;
                    };
                    let i = a.agg.members.iter().position(|m| m.name == *name)?;
                    let child = self.member(&cur, i)?;
                    if let Slot::Agg(a) = &mut cur {
                        a.cursor = i.saturating_add(1);
                    }
                    child
                }
                Designator::Index(i) => {
                    index = Some(*i);
                    let Slot::Array(a) = &cur else {
                        return None;
                    };
                    if a.len.is_some_and(|l| *i >= l) {
                        return None;
                    }
                    let child = a.elem.copy();
                    if let Slot::Array(a) = &mut cur {
                        a.cursor = i.saturating_add(1);
                    }
                    child
                }
            };
            cur = next;
        }
        // The root's positional cursor continues after the first
        // designator.
        if let Some(first) = designators.first() {
            match first {
                Designator::Field(name) => {
                    if let Slot::Agg(a) = slot
                        && let Some(i) =
                            a.agg.members.iter().position(|m| m.name == *name)
                    {
                        a.cursor = i.saturating_add(1);
                    }
                }
                Designator::Index(i) => {
                    if let Slot::Array(a) = slot {
                        a.cursor = i.saturating_add(1);
                    }
                }
            }
        }
        Some((cur, index))
    }

    fn cursor(&self, slot: &Slot<'a>) -> Option<u32> {
        match slot {
            Slot::Array(a) => Some(a.cursor),
            _ => None,
        }
    }

    /// The slot child at the current cursor without moving the parent.
    fn peek(&mut self, slot: &Slot<'a>) -> Option<Slot<'a>> {
        match slot {
            Slot::Callable(h) => Some(Slot::Callable(h.clone())),
            Slot::Array(a) => Some(a.elem.copy()),
            Slot::Agg(a) => {
                if a.union && a.cursor > 0 {
                    return None;
                }
                self.member(slot, a.cursor)
            }
        }
    }

    /// The element/member slot, consuming exactly one cursor step even
    /// when the member is not a slot (a `tag` field between callbacks).
    fn at(&mut self, slot: &mut Slot<'a>) -> Option<Slot<'a>> {
        let child = self.peek(slot);
        self.advance(slot);
        child
    }

    fn advance(&mut self, slot: &mut Slot<'a>) {
        match slot {
            Slot::Agg(a) => a.cursor = (a.cursor + 1).min(a.agg.members.len()),
            Slot::Array(a) => {
                a.cursor = a.cursor.saturating_add(1);
                if let Some(l) = a.len {
                    a.cursor = a.cursor.min(l.saturating_add(1));
                }
            }
            Slot::Callable(_) => {}
        }
    }

    /// The slot a member's type denotes.
    fn member(&mut self, slot: &Slot<'a>, idx: usize) -> Option<Slot<'a>> {
        let Slot::Agg(a) = slot else {
            return None;
        };
        let file = a.file;
        let m: &'a CMember = a.agg.members.get(idx)?;
        let closure = self.idx.closure(file);
        let mut path = a.path.clone();
        path.push((m.name.as_str(), None));
        let holder = Holder {
            file,
            decl: a.decl,
            field: m.name.as_str(),
            path,
        };
        member_slot(self.idx, m, file, &closure, holder, 0)
    }

    /// Record the value at a slot.
    fn value(&mut self, node: &'a CInitItem, slot: &mut Slot<'a>, index: Option<u32>) {
        match node {
            CInitItem::List(inner) => self.list(inner, slot),
            CInitItem::Name { .. } | CInitItem::Macro { .. } | CInitItem::Other => {
                if let Some(h) = slot.holder() {
                    self.out.push(Filled {
                        holder: h,
                        index,
                        name: match node {
                            CInitItem::Name { name, .. } => Some(name.as_str()),
                            _ => None,
                        },
                    });
                }
            }
            CInitItem::Field { .. } | CInitItem::Index { .. } => {
                self.list(std::slice::from_ref(node), slot)
            }
        }
    }

    /// Resolve a designator index. A GNU `[a ... b]` range is not a
    /// single index and stays unknown.
    fn index(&self, index: &CInitIndex) -> Option<u32> {
        match index {
            CInitIndex::Literal(i) => Some(*i),
            CInitIndex::Macro(text) => self.literal(text),
        }
    }

    fn literal(&self, text: &str) -> Option<u32> {
        let text = text.trim();
        if text.contains("...") {
            return None;
        }
        cgg_core::indirect_c::slot_index(text)
    }
}

enum Designator<'x> {
    Field(&'x str),
    Index(u32),
}
