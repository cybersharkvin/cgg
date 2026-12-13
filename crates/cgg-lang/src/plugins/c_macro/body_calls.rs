//! Calls spelled in C macro replacement lists. These belong to the
//! invocation's C scope, not the file (often a header) that spells them.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use cgg_core::{
    FileFacts, FnMacro, RefRecord,
    facts::CMacroDirective,
    indirect_c::{CCallbackArg, CFieldSite, CMacroCall},
};
use tree_sitter::{Node, Parser};

use super::{INCLUDE_DEPTH, MAX_EXPANSION_BYTES, Tok, lex, normalize};

pub(in crate::plugins) fn non_function_directive(
    node: Node,
    src: &[u8],
) -> Option<CMacroDirective> {
    let byte = node.start_byte() as u32;
    if node.kind() == "preproc_def" {
        let name = node.child_by_field_name("name")?.utf8_text(src).ok()?;
        let value = node
            .child_by_field_name("value")
            .and_then(|v| v.utf8_text(src).ok())
            .unwrap_or("")
            .trim()
            .to_string();
        return Some(CMacroDirective::Object {
            name: name.into(),
            byte,
            value,
        });
    }
    let directive = node.child_by_field_name("directive")?.utf8_text(src).ok()?;
    if directive.strip_prefix('#')?.trim() != "undef" {
        return None;
    }
    let arg = node.child_by_field_name("argument")?.utf8_text(src).ok()?;
    let name = lex(arg)?.into_iter().find(|t| *t != Tok::Ws)?;
    let Tok::Ident(name) = name else { return None };
    Some(CMacroDirective::Undef {
        name: name.into(),
        byte,
        conditional: conditional(node, src),
    })
}

pub(in crate::plugins) fn conditional(node: Node, src: &[u8]) -> bool {
    let mut parent = node.parent();
    while let Some(n) = parent {
        match n.kind() {
            "preproc_if" | "preproc_else" | "preproc_elif" | "preproc_elifdef" => {
                return true;
            }
            "preproc_ifdef" if !include_guard(n, src) && !linkage_wrapper(n, src) => {
                return true;
            }
            _ => parent = n.parent(),
        }
    }
    false
}

/// In dual-language headers, only the `extern "C" {` and `}` tokens
/// are conditional. The C grammar can put everything between the two
/// `#endif`s inside a single linkage specification and `preproc_ifdef`.
pub(crate) fn linkage_wrapper(n: Node, src: &[u8]) -> bool {
    if !n
        .child_by_field_name("name")
        .is_some_and(|name| &src[name.byte_range()] == b"__cplusplus")
    {
        return false;
    }
    let mut lines = src[n.byte_range()]
        .split(|&b| b == b'\n')
        .map(<[u8]>::trim_ascii);
    if lines.next() != Some(b"#ifdef __cplusplus")
        || lines.next_back() != Some(b"#endif")
        || lines.next_back() != Some(b"}")
        || lines.next_back() != Some(b"#ifdef __cplusplus")
    {
        return false;
    }
    let open = match lines.next() {
        Some(b"extern \"C\" {") => true,
        Some(b"extern \"C\"") => lines.next() == Some(b"{"),
        _ => false,
    };
    open && lines.next() == Some(b"#endif")
}

/// A file-enclosing `#ifndef NAME` with a leading `#define NAME` and no
/// alternative is read as an include guard, not a configuration choice.
pub(crate) fn include_guard(node: Node, src: &[u8]) -> bool {
    if node.child(0).is_none_or(|n| n.kind() != "#ifndef")
        || node.parent().is_none_or(|n| n.kind() != "translation_unit")
        || node.child_by_field_name("alternative").is_some()
    {
        return false;
    }
    let mut siblings = node.parent().unwrap().walk();
    if node
        .parent()
        .unwrap()
        .named_children(&mut siblings)
        .any(|n| n != node && n.kind() != "comment")
    {
        return false;
    }
    let Some(name) = node.child_by_field_name("name") else {
        return false;
    };
    let mut next = name.next_named_sibling();
    while let Some(n) = next {
        if n.kind() != "comment" {
            return n.kind() == "preproc_def"
                && n.child_by_field_name("name")
                    .is_some_and(|d| src[d.byte_range()] == src[name.byte_range()]);
        }
        next = n.next_named_sibling();
    }
    false
}

type MacroId = (usize, usize);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Binding {
    Function(MacroId),
    Blocked,
    Undef,
}

struct Definition {
    file: usize,
    byte: u32,
    binding: Binding,
    /// Earliest offset where this definition guarantees a binding, even
    /// without knowing which preprocessor branch is active.
    ready_at: Option<u32>,
    /// Enclosing conditional arm of a function definition.
    arm: Option<u32>,
}

impl Definition {
    fn guarded(&self) -> bool {
        self.ready_at != Some(self.byte)
    }
}

struct Include {
    file: Option<usize>,
    byte: u32,
    conditional: bool,
}

pub(super) struct Index<'a> {
    names: HashMap<&'a str, Vec<Definition>>,
    includes: Vec<Vec<Include>>,
    pub(super) macros: &'a [Vec<FnMacro>],
    /// Object-like definitions, for the few that are a constant table
    /// index. A `#undef` is an entry with no value.
    objects: HashMap<&'a str, Vec<ObjectDef<'a>>>,
}

struct ObjectDef<'a> {
    file: usize,
    byte: u32,
    value: Option<&'a str>,
    conditional: bool,
}

struct Search {
    path: [usize; INCLUDE_DEPTH as usize + 1],
    budget: usize,
    missing_header: bool,
    /// A wrapper definition already selected on this expansion path.
    /// Its sibling helpers in the same conditional arm exist whenever it does.
    arm: Option<(usize, u32)>,
}

impl<'a> Index<'a> {
    /// An exact quoted include can contribute one definition. Do not pick
    /// one of several active candidates or resolve through a guessed path.
    pub(super) fn lookup(&self, file: usize, byte: u32, name: &str) -> Option<Binding> {
        self.lookup_in_arm(file, byte, name, None)
    }

    fn lookup_in_arm(
        &self,
        file: usize,
        byte: u32,
        name: &str,
        arm: Option<(usize, u32)>,
    ) -> Option<Binding> {
        let defs = self.names.get(name)?;
        let mut search = Search {
            path: [usize::MAX; INCLUDE_DEPTH as usize + 1],
            budget: 128,
            missing_header: false,
            arm,
        };
        let binding = self.in_scope(file, byte, defs, 0, &mut search)?;
        if search.missing_header
            && matches!(binding, Binding::Function((f,i)) if self.macros[f][i].conditional)
        {
            Some(Binding::Blocked)
        } else {
            Some(binding)
        }
    }

    /// The function-like macro a replacement expands in the initializer
    /// pass: the file's own last definition (an `#undef` resets), else the
    /// one definition across the include closure. Unlike a call, this pass
    /// only substitutes text and needs no conditional proof.
    pub(super) fn fn_definition(
        &self,
        file: usize,
        byte: u32,
        name: &str,
    ) -> Option<MacroId> {
        let defs = self.names.get(name)?;
        let latest = |f: usize, limit: u32| {
            let reset = defs
                .iter()
                .filter(|d| {
                    d.file == f && d.byte < limit && matches!(d.binding, Binding::Undef)
                })
                .map(|d| d.byte)
                .max();
            let mut after = defs.iter().filter(|d| {
                d.file == f && d.byte < limit && reset.is_none_or(|r| r < d.byte)
            });
            (after.next_back(), reset)
        };
        let (last, reset) = latest(file, byte);
        if let Some(d) = last {
            match d.binding {
                // An explicit `#undef` is a barrier: earlier includes do
                // not come back.
                Binding::Undef => return None,
                Binding::Function(id) if !d.ready_at.is_some_and(|r| r != d.byte) => {
                    return Some(id);
                }
                Binding::Function(_) => {
                    // A conditional definition is only a witness when no
                    // mutually exclusive arm also reaches this point.
                    let exclusive = defs.iter().any(|p| {
                        p.file == file
                            && p.byte < d.byte
                            && reset.is_none_or(|r| r < p.byte)
                            && matches!(p.binding, Binding::Function(_))
                            && p.ready_at.is_some_and(|r| r != p.byte)
                            && p.arm != d.arm
                    });
                    if exclusive {
                        return None;
                    }
                    let Binding::Function(id) = d.binding else {
                        unreachable!()
                    };
                    return Some(id);
                }
                Binding::Blocked => {}
            }
        }
        let mut seen = vec![file];
        let mut todo = vec![file];
        let mut found: Option<MacroId> = None;
        while let Some(f) = todo.pop() {
            for inc in &self.includes[f] {
                if inc.byte >= byte {
                    continue;
                }
                let Some(g) = inc.file else { continue };
                if seen.contains(&g) {
                    continue;
                }
                seen.push(g);
                todo.push(g);
                let (Some(d), _) = latest(g, u32::MAX) else {
                    continue;
                };
                let Binding::Function(id) = d.binding else {
                    continue;
                };
                match found {
                    None => found = Some(id),
                    Some(prev) if prev == id => {}
                    Some(_) => return None,
                }
            }
        }
        found
    }

    /// The replacement text of an object-like macro when exactly one
    /// definition is in effect at `byte`, `#undef` respected. A
    /// conditional definition, an unresolved quoted header, or two
    /// disagreeing definitions make it unusable.
    pub(super) fn object(&self, file: usize, byte: u32, name: &str) -> Option<&'a str> {
        let defs = self.objects.get(name)?;
        let mut path = [usize::MAX; INCLUDE_DEPTH as usize + 1];
        self.object_in(file, byte, defs, 0, &mut path)
    }

    fn object_in(
        &self,
        file: usize,
        byte: u32,
        defs: &[ObjectDef<'a>],
        depth: usize,
        path: &mut [usize; INCLUDE_DEPTH as usize + 1],
    ) -> Option<&'a str> {
        if path[..depth].contains(&file) || depth == path.len() {
            return None;
        }
        path[depth] = file;
        let reset = defs
            .iter()
            .filter(|d| d.file == file && d.byte < byte && d.value.is_none())
            .map(|d| d.byte)
            .max();
        let after_reset = |b: u32| reset.is_none_or(|r| r < b);
        let mut found: Option<Option<&'a str>> = None;
        for d in defs
            .iter()
            .filter(|d| d.file == file && d.byte < byte && after_reset(d.byte))
        {
            if d.conditional {
                return None;
            }
            match found {
                None => found = Some(d.value),
                Some(v) if v == d.value => {}
                Some(_) => return None,
            }
        }
        let mut included: Option<&'a str> = None;
        for inc in &self.includes[file] {
            if inc.byte >= byte || !after_reset(inc.byte) {
                continue;
            }
            // An unresolved header or a conditional include may hide the
            // name; the value is still the best one in the visible
            // closure, so it is not by itself a reason to abstain.
            let Some(incfile) = inc.file else {
                continue;
            };
            if let Some(v) = self.object_in(incfile, u32::MAX, defs, depth + 1, path) {
                match included {
                    None => included = Some(v),
                    Some(w) if w == v => {}
                    Some(_) => return None,
                }
            }
        }
        match (found.flatten(), included) {
            (Some(a), Some(b)) if a != b => None,
            (Some(a), _) | (_, Some(a)) => Some(a),
            _ => None,
        }
    }

    fn in_scope(
        &self,
        file: usize,
        byte: u32,
        defs: &[Definition],
        depth: usize,
        search: &mut Search,
    ) -> Option<Binding> {
        if search.path[..depth].contains(&file) {
            return None;
        }
        if depth == search.path.len() || search.budget == 0 {
            return Some(Binding::Blocked);
        }
        search.budget -= 1;
        search.path[depth] = file;
        let defs_here = || defs.iter().filter(|d| d.file == file && d.byte < byte);
        let reset = defs_here()
            .filter(|d| matches!(d.binding, Binding::Undef))
            .map(|d| d.byte)
            .max();
        let after_reset = |b| reset.is_none_or(|r| r < b);
        let mut found = None;
        let mut available = false;
        let mut guarded = true;
        for d in defs_here().filter(|d| after_reset(d.byte)) {
            guarded &= d.guarded();
            if matches!(d.binding, Binding::Blocked) || (found.is_some() && !guarded) {
                return Some(Binding::Blocked);
            }
            found = Some(d.binding);
            available |= d.ready_at.is_some_and(|end| end <= byte);
            if let (Some((owner, arm)), Binding::Function((f, i))) =
                (search.arm, d.binding)
            {
                available |= owner == f && self.macros[f][i].preproc_arm == Some(arm);
            }
        }
        if found.is_some() && !available {
            return Some(Binding::Blocked);
        }
        for inc in &self.includes[file] {
            if inc.byte >= byte || !after_reset(inc.byte) {
                continue;
            }
            let Some(included) = inc.file else {
                // An unresolved quoted header can override a guarded
                // default. Do not guess the header from its basename.
                search.missing_header = true;
                continue;
            };
            if let Some(binding) =
                self.in_scope(included, u32::MAX, defs, depth + 1, search)
            {
                if inc.conditional || !matches!(binding, Binding::Function(_)) {
                    return Some(Binding::Blocked);
                }
                if let (Some(Binding::Function(a)), Binding::Function(b)) =
                    (found, binding)
                    && a != b
                {
                    return Some(Binding::Blocked);
                }
                found = Some(binding);
            }
        }
        found.or(reset.map(|_| Binding::Undef))
    }
}

/// Check alias expansion in the actual include context, before declarations
/// are unified. The graph resolver later joins only these physical witnesses.
fn bind_aliases(files: &mut [&mut FileFacts], index: &Index<'_>) {
    for file in 0..files.len() {
        let mut refs = std::mem::take(&mut files[file].c_alias_refs);
        if refs.is_empty() {
            continue;
        }
        for r in &mut refs {
            let shadowed = r.chain.drain(..).any(|(name, byte)| {
                index.includes[file]
                    .iter()
                    .filter(|i| i.byte > byte && i.byte < r.site_byte)
                    .any(|i| {
                        i.file
                            .is_none_or(|h| index.lookup(h, u32::MAX, &name).is_some())
                    })
            });
            if shadowed {
                continue;
            }
            match index.lookup(file, r.site_byte, &r.name) {
                Some(Binding::Function((h, m))) => {
                    r.macro_def =
                        Some((files[h].path.clone(), index.macros[h][m].start_byte));
                    if let Some(cf) = files[file].c_indirect.as_deref_mut()
                        && let Some(call) = cf.macro_calls.iter_mut().find(|c| {
                            c.site_byte == r.site_byte && c.macro_name == r.spelled
                        })
                    {
                        call.macro_name.clone_from(&r.name);
                    }
                }
                Some(Binding::Blocked) => {}
                None | Some(Binding::Undef) => {
                    let mut visited = HashSet::from([file]);
                    let mut stack = vec![(file, r.site_byte)];
                    while let Some((f, end)) = stack.pop() {
                        for d in &files[f].definitions {
                            if d.simple_name == r.name
                                && d.start_byte < end
                                && d.template.is_none()
                                && !d.attributes.iter().any(|a| a == "macro")
                            {
                                r.decls.push((files[f].path.clone(), d.start_byte));
                                r.local_linkage |= d
                                    .signature_hint
                                    .split('(')
                                    .next()
                                    .unwrap_or("")
                                    .split_whitespace()
                                    .any(|w| w == "static");
                            }
                        }
                        for i in &index.includes[f] {
                            if i.byte >= end
                                || (i.conditional
                                    && files[f]
                                        .c_indirect
                                        .as_deref()
                                        .and_then(|cf| cf.include_active.get(&i.byte))
                                        != Some(&true))
                            {
                                continue;
                            }
                            if let Some(h) = i.file
                                && visited.insert(h)
                            {
                                stack.push((h, u32::MAX));
                            }
                        }
                    }
                }
            }
        }
        files[file].c_alias_refs = refs;
    }
}

pub(super) fn expand(files: &mut [&mut FileFacts], macros: &[Vec<FnMacro>], sites: bool) {
    let directives: Vec<_> = files
        .iter_mut()
        .map(|f| std::mem::take(&mut f.c_macro_directives))
        .collect();
    let any_macro = files
        .iter()
        .zip(macros)
        .any(|(f, ms)| f.language == "c" && ms.iter().any(|m| m.body.contains('(')));
    let any_callback = sites
        && files.iter().any(|f| {
            f.c_indirect.as_deref().is_some_and(|cf| {
                !cf.callback_sites.is_empty() || !cf.callback_args.is_empty()
            })
        });
    let any_init = sites
        && files.iter().any(|f| {
            f.c_indirect
                .as_deref()
                .is_some_and(|cf| !cf.initializers.is_empty())
        });
    let aliases = files.iter().any(|f| !f.c_alias_refs.is_empty());
    if !any_macro && !any_callback && !any_init && !aliases {
        return;
    }
    let mut names: HashMap<&str, Vec<Definition>> = HashMap::new();
    let mut objects: HashMap<&str, Vec<ObjectDef>> = HashMap::new();
    for (file, (facts, ms)) in files.iter().zip(macros).enumerate() {
        if facts.language != "c" {
            continue;
        }
        for (i, m) in ms.iter().enumerate() {
            let binding = Binding::Function((file, i));
            names.entry(&m.name).or_default().push(Definition {
                file,
                byte: m.start_byte,
                binding,
                ready_at: if m.conditional {
                    m.guard_end
                } else {
                    Some(m.start_byte)
                },
                arm: m.preproc_arm,
            });
        }
        for d in &directives[file] {
            match d {
                CMacroDirective::Object { name, byte, value } => {
                    objects.entry(name).or_default().push(ObjectDef {
                        file,
                        byte: *byte,
                        value: (!value.is_empty()).then_some(value.as_str()),
                        conditional: false,
                    })
                }
                CMacroDirective::Undef { name, byte, .. } => {
                    objects.entry(name).or_default().push(ObjectDef {
                        file,
                        byte: *byte,
                        value: None,
                        conditional: false,
                    })
                }
                CMacroDirective::ConditionalInclude(_) => {}
            }
            let (name, byte, binding) = match d {
                CMacroDirective::Object { name, byte, .. } => {
                    (name, *byte, Binding::Blocked)
                }
                CMacroDirective::Undef {
                    name,
                    byte,
                    conditional,
                } => (
                    name,
                    *byte,
                    if *conditional {
                        Binding::Blocked
                    } else {
                        Binding::Undef
                    },
                ),
                CMacroDirective::ConditionalInclude(_) => continue,
            };
            names.entry(name).or_default().push(Definition {
                file,
                byte,
                binding,
                ready_at: Some(byte),
                arm: None,
            });
        }
    }
    // Only definitions of the same name in the same file can form a
    // guard group. A reset, object definition or unconditional override
    // splits it. Never borrow a fallback from another include path.
    let mut previous = HashMap::new();
    for defs in names.values_mut().filter(|defs| defs.len() > 1) {
        defs.sort_unstable_by_key(|d| (d.file, d.byte));
        for pair in defs.windows(2) {
            let [a, b] = pair else { unreachable!() };
            if a.file == b.file
                && a.guarded()
                && b.guarded()
                && let (Binding::Function(first), Binding::Function(next)) =
                    (a.binding, b.binding)
            {
                previous.insert(next, first);
            }
        }
    }
    let paths: HashMap<_, _> = files
        .iter()
        .enumerate()
        .filter(|(_, f)| f.language == "c")
        .map(|(i, f)| (normalize(&f.path), i))
        .collect();
    let includes = files
        .iter()
        .zip(&directives)
        .map(|(f, dirs)| {
            let dir = f.path.parent().unwrap_or(Path::new(""));
            f.imports
                .iter()
                .filter(|i| i.kind == "include")
                .map(|i| {
                    let file = paths.get(&normalize(&dir.join(&i.path))).copied();
                    let conditional =
                        dirs.contains(&CMacroDirective::ConditionalInclude(i.site_byte));
                    Include {
                        file,
                        byte: i.site_byte,
                        conditional,
                    }
                })
                .collect()
        })
        .collect();
    let index = Index {
        names,
        includes,
        macros,
        objects,
    };
    if aliases {
        bind_aliases(files, &index);
    }
    let mut cache = HashMap::new();
    // Reuse the worklist across invocations. It doubles as the visited
    // set: a repeated macro body adds no new terminal names at this byte.
    let mut work = Vec::new();
    let mut field_cache = HashMap::new();
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_c::LANGUAGE.into())
        .expect("bundled C grammar");
    if sites {
        super::table_inits::expand(files, &index, &mut parser);
        included_fields::collect(files, &index, &mut parser);
    }
    for (file, f) in files
        .iter_mut()
        .enumerate()
        .filter(|(_, f)| f.language == "c")
    {
        let mut refs: Vec<RefRecord> = Vec::new();
        for site in &f.references {
            if !site.receiver_hint.is_empty() || site.dot_call || site.value_ref {
                continue;
            }
            let Some(Binding::Function(id)) =
                index.lookup(file, site.site_byte, &site.name)
            else {
                continue;
            };
            const MAX_BODIES_PER_SITE: usize = 32;
            work.clear();
            work.push(id);
            let start = refs.len();
            let mut next = 0;
            while next < work.len() {
                let id = work[next];
                next += 1;
                // Cache syntax, not terminal bindings: the latter depend on
                // the includes and redefinitions visible at this invocation.
                let body = cache.entry(id).or_insert_with(|| {
                    BodyCalls::agreed(id, macros, &previous, &mut parser)
                });
                for (name, outer) in &body.named {
                    if outer.iter().any(|p| {
                        matches!(
                            index.lookup(file, site.site_byte, p),
                            Some(Binding::Function(_) | Binding::Blocked)
                        )
                    }) {
                        continue; // an enclosing macro can discard this argument
                    }
                    match index.lookup(file, site.site_byte, name) {
                        Some(Binding::Function(child)) => {
                            if body.follow_wrappers
                                && work.len() < MAX_BODIES_PER_SITE
                                && !work.contains(&child)
                            {
                                work.push(child);
                            }
                        }
                        Some(Binding::Blocked) => {}
                        _ if !refs[start..].iter().any(|r| r.name == *name) => {
                            refs.push(RefRecord {
                                name: name.clone(),
                                site_byte: site.site_byte,
                                site_line: site.site_line,
                                ..Default::default()
                            });
                        }
                        _ => {}
                    }
                }
            }
        }
        f.c_macro_body_refs = refs;
        if !sites {
            continue;
        }
        let Some(cf) = f.c_indirect.as_deref_mut() else {
            continue;
        };
        let calls = std::mem::take(&mut cf.macro_calls);
        for call in &calls {
            let Some(Binding::Function(id)) =
                index.lookup(file, call.site_byte, &call.macro_name)
            else {
                continue;
            };
            let key = (id, call.args.clone());
            let target = field_cache.entry(key).or_insert_with(|| {
                field_template(
                    &index,
                    id,
                    &previous,
                    file,
                    call.site_byte,
                    call,
                    &mut parser,
                )
            });
            let Some((target, transparent)) = target.as_ref() else {
                continue;
            };
            let Some(actual) =
                call.actuals.iter().find(|a| a.position == target.position)
            else {
                continue;
            };
            // `F(&p->state)` with `#define F(x) x->slot()` does *not*
            // call a member of (&p->state): postfix -> binds before &.
            if (actual.address_of && !target.parenthesized)
                || matches!(
                    index.lookup(file, call.site_byte, &target.field),
                    Some(Binding::Blocked | Binding::Function(_))
                )
            {
                continue;
            }
            // Only a replacement list that *is* this one member call makes
            // the argument expression evaluate exactly at the call, so the
            // store immediately before the invocation still dominates it.
            // The store must be the definite local one extraction found,
            // on the same member, written with the operator the argument
            // shape needs for the body's operator.
            let local_store = if *transparent
                && let Some(byte) = actual.local_store
                && actual.projection.is_none()
                && let Some(store) = cf.store_at(byte)
                && !store.arrow
                && !store.shadowed
                && store.field == target.field
                && store.array == target.array
                && store.index == target.index
                && actual.address_of == target.arrow
            {
                Some(byte)
            } else {
                None
            };
            cf.sites.push(CFieldSite {
                field: target.field.clone(),
                recv: actual.recv.clone(),
                arrow: target.arrow,
                array: target.array,
                index: target.index,
                macro_name: Some(call.macro_name.clone()),
                projection: actual.projection.clone(),
                address_of: actual.address_of,
                local_store,
                site_byte: call.site_byte,
                site_line: call.site_line,
            });
        }
        // A parameter whose own spelling is macro-active where it is
        // called does not reach the parser's formal; the graph expands it
        // through the macro body instead, not as a direct callback.
        cf.callback_sites.retain(|site| {
            matches!(
                index.lookup(file, site.site_byte, &site.name),
                None | Some(Binding::Undef)
            )
        });
        let args = std::mem::take(&mut cf.callback_args);
        if args.is_empty() {
            continue;
        }
        for arg in args {
            debug_assert!(!arg.from_macro);
            // The value token itself is rewritten before it can be a
            // function designator.
            if matches!(
                index.lookup(file, arg.site_byte, &arg.value),
                Some(Binding::Function(_) | Binding::Blocked)
            ) {
                continue;
            }
            let id = match index.lookup(file, arg.site_byte, &arg.callee) {
                Some(Binding::Function(id)) => id,
                Some(Binding::Blocked) => continue,
                _ => {
                    cf.callback_args.push(arg);
                    continue;
                }
            };
            let Some(m) = macros.get(id.0).and_then(|ms| ms.get(id.1)) else {
                continue;
            };
            // Only the first variadic actual can be positioned without
            // knowing how the earlier ones expand.
            if arg.position as usize >= m.params.len() {
                continue;
            }
            let mut forwarder = Forwarder {
                index: &index,
                previous: &previous,
                parser: &mut parser,
                file,
                site_byte: arg.site_byte,
                depth: 0,
                steps: 0,
                stack: Vec::new(),
            };
            let Some(summary) = forwarder.summary(id, arg.position) else {
                continue;
            };
            for (callee, position) in summary.terminals {
                cf.callback_args.push(CCallbackArg {
                    callee,
                    position,
                    value: arg.value.clone(),
                    site_byte: arg.site_byte,
                    from_macro: true,
                });
            }
        }
    }
}

#[path = "included_fields.rs"]
mod included_fields;

/// One macro argument expression's expansion: how many argument slots it
/// contributes, which of them are the chosen formal, how many calls in it
/// run, and whether the formal is evaluated at all.
///
/// `width` is `None` only for a statement-shaped replacement, which cannot
/// be an argument value. Callers refuse an unknown width where it shifts a
/// later position instead of assuming one slot.
#[derive(Debug, Default, PartialEq, Eq)]
struct CallbackSummary {
    outs: Vec<bool>,
    terminals: Vec<(String, u32)>,
    used: bool,
    width: Option<u32>,
}

impl CallbackSummary {
    fn value() -> Self {
        Self {
            outs: vec![true],
            terminals: Vec::new(),
            used: true,
            width: Some(1),
        }
    }

    fn opaque() -> Self {
        Self {
            outs: vec![false],
            terminals: Vec::new(),
            used: false,
            width: Some(1),
        }
    }

    fn statement() -> Self {
        Self {
            outs: vec![false],
            terminals: Vec::new(),
            used: false,
            width: None,
        }
    }

    /// Add one evaluated call nested in a container that stays one slot.
    fn absorb(&mut self, other: Self) {
        self.used |= other.used;
        self.terminals.extend(other.terminals);
    }

    /// Combine two views of the same macro expansion (different formals).
    fn merge_same(&mut self, other: Self) -> Option<()> {
        if self.width != other.width {
            return None;
        }
        let len = self.outs.len().max(other.outs.len());
        self.outs.resize(len, false);
        for (i, carried) in other.outs.into_iter().enumerate() {
            self.outs[i] |= carried;
        }
        self.used |= other.used;
        self.terminals.extend(other.terminals);
        Some(())
    }
}

/// Bounded expansion of one macro invocation argument through nested
/// macros, without substituting text. Only structural positions count: a
/// formal that is stringified, pasted, dropped or placed where it is not
/// an evaluated call argument stops the transfer.
struct Forwarder<'a, 'b> {
    index: &'a Index<'b>,
    previous: &'a HashMap<MacroId, MacroId>,
    parser: &'a mut Parser,
    file: usize,
    site_byte: u32,
    depth: u32,
    steps: u32,
    /// Macros being expanded, innermost last.
    stack: Vec<MacroId>,
}

/// A replacement list nested this deep is not followed.
const MAX_FORWARD_DEPTH: u32 = 16;
/// Nor is a forwarding proof that takes this many analysis steps; a body
/// that branches on the same helper can otherwise double per level.
const MAX_FORWARD_STEPS: u32 = 1024;

impl Forwarder<'_, '_> {
    /// Charge one step; `None` once the proof is too large to finish.
    fn step(&mut self) -> Option<()> {
        self.steps += 1;
        (self.steps <= MAX_FORWARD_STEPS).then_some(())
    }

    fn summary(&mut self, id: MacroId, formal: u32) -> Option<CallbackSummary> {
        self.step()?;
        if self.depth > MAX_FORWARD_DEPTH {
            return None;
        }
        self.depth += 1;
        self.stack.push(id);
        let result = self.summary_inner(id, formal);
        self.stack.pop();
        self.depth -= 1;
        let result = result?;
        // Every guarded alternative of this name, wherever it is used,
        // must forward identically.
        let mut cursor = self.previous.get(&id).copied();
        while let Some(alternative) = cursor {
            let mut other = self.summary(alternative, formal)?;
            other.terminals.sort_unstable();
            other.terminals.dedup();
            if other != result {
                return None;
            }
            cursor = self.previous.get(&alternative).copied();
        }
        Some(result)
    }

    fn summary_inner(&mut self, id: MacroId, formal: u32) -> Option<CallbackSummary> {
        let m = self.index.macros.get(id.0)?.get(id.1)?;
        let (tree, text) = body_tree(m, self.parser)?;
        let body = body_node(&tree)?;
        let locals = crate::locals::collect("c", &tree, text.as_bytes());
        let mut summary = match sole_body_expression(body) {
            Some(expr) => self.expression(expr, m, &text, &locals, formal)?,
            None => {
                // A statement replacement is not an argument value; only
                // the calls evaluated inside it matter.
                let mut summary = CallbackSummary::statement();
                self.calls_of(body, m, &text, &locals, formal, &mut summary)?;
                summary
            }
        };
        summary.terminals.sort_unstable();
        summary.terminals.dedup();
        Some(summary)
    }

    fn expression(
        &mut self,
        expr: Node,
        m: &FnMacro,
        text: &str,
        locals: &[cgg_core::LocalBinding],
        formal: u32,
    ) -> Option<CallbackSummary> {
        self.step()?;
        if skipped(expr) {
            return Some(CallbackSummary::opaque());
        }
        if expr.kind() == "parenthesized_expression" {
            let inner = sole_named_child(expr)?;
            let inner = self.expression(inner, m, text, locals, formal)?;
            // The value of `(a, b)` is `b`, and parentheses keep it one
            // slot however many commas the argument splices.
            let carried = inner.outs.last().copied().unwrap_or(false);
            return Some(CallbackSummary {
                outs: vec![carried],
                terminals: inner.terminals,
                used: inner.used,
                width: Some(1),
            });
        }
        let expr = unwrap_parens(expr);
        if formal_name(expr, m, text, locals, formal) {
            return Some(CallbackSummary::value());
        }
        match expr.kind() {
            "comma_expression" => {
                let mut summary = CallbackSummary {
                    width: Some(0),
                    ..Default::default()
                };
                let mut cursor = expr.walk();
                for child in expr.named_children(&mut cursor) {
                    let child = self.expression(child, m, text, locals, formal)?;
                    summary.width = summary.width.zip(child.width).map(|(a, b)| a + b);
                    summary.outs.extend(child.outs);
                    summary.used |= child.used;
                    summary.terminals.extend(child.terminals);
                }
                if summary.outs.is_empty() {
                    return Some(CallbackSummary::opaque());
                }
                Some(summary)
            }
            "call_expression" => self.call(expr, m, text, locals, formal),
            "pointer_expression" | "unary_expression" => {
                let operand = expr.child_by_field_name("argument");
                if operand.is_some_and(|o| {
                    formal_name(unwrap_parens(o), m, text, locals, formal)
                }) {
                    let operator = expr
                        .child_by_field_name("operator")
                        .and_then(|o| o.utf8_text(text.as_bytes()).ok());
                    if matches!(operator, Some("&" | "*")) {
                        return Some(CallbackSummary::value());
                    }
                }
                let mut summary = CallbackSummary::opaque();
                self.calls_of(expr, m, text, locals, formal, &mut summary)?;
                Some(summary)
            }
            _ => {
                let mut summary = CallbackSummary::opaque();
                self.calls_of(expr, m, text, locals, formal, &mut summary)?;
                Some(summary)
            }
        }
    }

    /// The formal is an argument of `call` (possibly through a nested
    /// macro), so every resulting slot is a terminal. Calls nested in an
    /// argument run only where the enclosing callee evaluates it.
    fn call(
        &mut self,
        call: Node,
        m: &FnMacro,
        text: &str,
        locals: &[cgg_core::LocalBinding],
        formal: u32,
    ) -> Option<CallbackSummary> {
        self.step()?;
        let Some(args) = call.child_by_field_name("arguments") else {
            return Some(CallbackSummary::opaque());
        };
        let function = call.child_by_field_name("function").map(unwrap_parens);
        let target = function.filter(|f| f.kind() == "identifier").and_then(|f| {
            let name = &text[f.byte_range()];
            let byte = f.start_byte() as u32;
            if m.params.iter().any(|p| p == name)
                || locals
                    .iter()
                    .any(|b| b.name == name && b.start_byte <= byte && byte < b.end_byte)
            {
                return None;
            }
            Some((name, f.start_byte() as u32))
        });
        let arm = self
            .stack
            .last()
            .and_then(|&(f, i)| self.index.macros[f][i].preproc_arm.map(|arm| (f, arm)));
        let bound = target.and_then(|(name, _)| {
            self.index
                .lookup_in_arm(self.file, self.site_byte, name, arm)
                .map(|b| (name, b))
        });
        let macro_id = match bound {
            Some((_, Binding::Function(id))) => Some(id),
            Some((_, Binding::Blocked)) => return None,
            _ => None,
        };
        let callee_formal = function.is_some_and(|f| {
            f.kind() == "identifier" && formal_name(f, m, text, locals, formal)
        });
        let mut summary = CallbackSummary {
            outs: if macro_id.is_some() {
                Vec::new()
            } else {
                vec![false]
            },
            terminals: Vec::new(),
            used: callee_formal,
            width: if macro_id.is_some() { None } else { Some(1) },
        };
        let mut named = Vec::new();
        let mut cursor = args.walk();
        for arg in args.named_children(&mut cursor) {
            if arg.kind() == "comment" {
                continue;
            }
            named.push(arg);
        }
        let last = named.len().saturating_sub(1);
        let mut shift = 0u32;
        for (index, arg) in named.iter().enumerate() {
            let at = index as u32 + shift;
            let inner = self.expression(*arg, m, text, locals, formal)?;
            match macro_id {
                None => {
                    // Every argument of a written call is evaluated.
                    let width = inner.width;
                    let carried: Vec<u32> = inner
                        .outs
                        .iter()
                        .enumerate()
                        .filter(|(_, c)| **c)
                        .map(|(k, _)| k as u32)
                        .collect();
                    summary.absorb(inner);
                    if let Some((name, _)) = target {
                        for k in carried {
                            summary.terminals.push((name.into(), at + k));
                        }
                    }
                    match width {
                        Some(width) => shift += width - 1,
                        None if index == last => {}
                        None => return None,
                    }
                }
                Some(id) => {
                    let mut shape: Option<CallbackSummary> = None;
                    let mut any = false;
                    for (k, _) in inner.outs.iter().enumerate().filter(|(_, c)| **c) {
                        let sub = self.summary(id, at + k as u32)?;
                        match &mut shape {
                            Some(all) => all.merge_same(sub)?,
                            None => shape = Some(sub),
                        }
                        any = true;
                    }
                    if !any {
                        // Probe this argument's own position for whether
                        // the macro evaluates it. Refuse a multi-slot value
                        // whose individual positions are not tracked.
                        let probe = if (at as usize) < m.params.len() {
                            at
                        } else {
                            u32::MAX
                        };
                        let shape = self.summary(id, probe)?;
                        if inner.width != Some(1) {
                            return None;
                        }
                        // An unused argument is not evaluated at all.
                        if shape.used {
                            summary.absorb(inner);
                        }
                        let width = shape.width?;
                        summary.outs.resize(width as usize, false);
                        summary.width = Some(width);
                        shift += width - 1;
                        continue;
                    }
                    let shape = shape?;
                    match summary.width {
                        None => summary.width = shape.width,
                        Some(width) if Some(width) != shape.width => return None,
                        Some(_) => {}
                    }
                    if shape.used {
                        summary.absorb(inner);
                    }
                    let len = summary.outs.len().max(shape.outs.len());
                    summary.outs.resize(len, false);
                    for (k, carried) in shape.outs.into_iter().enumerate() {
                        summary.outs[k] |= carried;
                    }
                    summary.used |= shape.used;
                    summary.terminals.extend(shape.terminals);
                    let width = summary.width?;
                    shift += width - 1;
                }
            }
        }
        if macro_id.is_some() && summary.outs.is_empty() {
            summary.outs.push(false);
        }
        Some(summary)
    }

    /// Calls directly under a non-call node, each handled as a whole.
    fn calls_of(
        &mut self,
        node: Node,
        m: &FnMacro,
        text: &str,
        locals: &[cgg_core::LocalBinding],
        formal: u32,
        summary: &mut CallbackSummary,
    ) -> Option<()> {
        self.step()?;
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            if skipped(child) {
                continue;
            }
            if child.kind() == "call_expression" {
                summary.absorb(self.call(child, m, text, locals, formal)?);
            } else {
                if formal_name(unwrap_parens(child), m, text, locals, formal) {
                    summary.used = true;
                }
                self.calls_of(child, m, text, locals, formal, summary)?;
            }
        }
        Some(())
    }
}

fn formal_name(
    expr: Node,
    m: &FnMacro,
    text: &str,
    locals: &[cgg_core::LocalBinding],
    formal: u32,
) -> bool {
    if expr.kind() != "identifier" {
        return false;
    }
    let name = &text[expr.byte_range()];
    if m.params.get(formal as usize).is_none_or(|p| p != name) {
        return false;
    }
    let byte = expr.start_byte() as u32;
    !locals
        .iter()
        .any(|b| b.name == name && b.start_byte <= byte && byte < b.end_byte)
}

fn sole_body_expression(body: Node) -> Option<Node> {
    let stmt = sole_named_child(body)?;
    if stmt.kind() != "expression_statement" {
        return None;
    }
    sole_named_child(stmt)
}

#[derive(Default)]
struct BodyCalls {
    named: Vec<(String, Vec<String>)>,
    // A nested body can use a name shadowed by a declaration in the
    // outer body. Without substituting lexical scopes, don't follow it.
    follow_wrappers: bool,
}

impl BodyCalls {
    fn agreed(
        id: MacroId,
        macros: &[Vec<FnMacro>],
        previous: &HashMap<MacroId, MacroId>,
        parser: &mut Parser,
    ) -> Self {
        let mut result = calls(&macros[id.0][id.1], parser);
        let Some(mut prev) = previous.get(&id).copied() else {
            return result;
        };
        // Only compare outer calls. Arguments can disappear on expansion.
        let outer = |body: &mut Self| {
            body.named.retain(|(_, parents)| parents.is_empty());
            body.named.sort_unstable();
            body.named.dedup();
        };
        outer(&mut result);
        while !result.named.is_empty() {
            let mut alt = calls(&macros[prev.0][prev.1], parser);
            outer(&mut alt);
            if alt.named != result.named {
                return Self::default();
            }
            result.follow_wrappers &= alt.follow_wrappers;
            let Some(&p) = previous.get(&prev) else { break };
            prev = p;
        }
        result
    }
}

/// The outer call names matter: a macro may discard its arguments, so
/// `MACRO(helper())` does not by itself make `helper` an executable call.
fn calls(m: &FnMacro, parser: &mut Parser) -> BodyCalls {
    let Some((tree, text)) = body_tree(m, parser) else {
        return BodyCalls::default();
    };
    let Some(body) = body_node(&tree) else {
        return BodyCalls::default();
    };
    let locals = crate::locals::collect("c", &tree, text.as_bytes());
    let mut out = Vec::new();
    let mut pending = vec![body];
    while let Some(n) = pending.pop() {
        if skipped(n) {
            continue;
        }
        if n.kind() == "call_expression" {
            let mut outer = Vec::new();
            let mut cur = Some(n);
            let mut shadowed = false;
            while let Some(call) = cur {
                if call.kind() == "call_expression" {
                    let Some(f) = call
                        .child_by_field_name("function")
                        .filter(|f| f.kind() == "identifier")
                    else {
                        shadowed = true;
                        break;
                    };
                    let name = &text[f.byte_range()];
                    let byte = f.start_byte() as u32;
                    if m.params.iter().any(|p| p == name)
                        || locals.iter().any(|b| {
                            b.name == name && b.start_byte <= byte && byte < b.end_byte
                        })
                    {
                        shadowed = true;
                        break;
                    }
                    outer.push(name);
                }
                cur = call.parent().filter(|p| *p != body);
            }
            if !shadowed && let Some((name, outer)) = outer.split_first() {
                out.push((
                    (*name).to_string(),
                    outer.iter().map(|s| (*s).to_string()).collect(),
                ));
            }
        }
        let mut cursor = n.walk();
        pending.extend(n.named_children(&mut cursor));
    }
    out.reverse();
    BodyCalls {
        named: out,
        follow_wrappers: locals.is_empty(),
    }
}

#[derive(Clone, PartialEq, Eq)]
struct FieldTemplate {
    /// Position among the *outer* invocation's arguments.
    position: u32,
    field: String,
    arrow: bool,
    parenthesized: bool,
    array: bool,
    /// Only a constant index is kept; an array site without one cannot
    /// name an element.
    index: Option<u32>,
}

/// Where a macro formal's argument ends up in the invocation being
/// expanded: a typed receiver position, a constant, or unknown.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ArgSlot {
    Pos(u32),
    Const(u32),
    Unknown,
}

type ArgMap = HashMap<u32, ArgSlot>;

/// The slot one macro invocation's replacement list calls, following
/// wrapper macros until a field or table-element call on a formal. `None`
/// unless every guarded alternative and every slot agrees, and the
/// receiver really is the argument at an outer position.
///
/// The flag is true only when nothing but the wrapper calls cover the
/// argument, so the bound receiver is evaluated exactly at the
/// invocation and a preceding store still dominates it.
fn field_template(
    index: &Index<'_>,
    id: MacroId,
    previous: &HashMap<MacroId, MacroId>,
    file: usize,
    site_byte: u32,
    call: &CMacroCall,
    parser: &mut Parser,
) -> Option<(FieldTemplate, bool)> {
    let mut map = ArgMap::new();
    for (position, text) in call.args.iter().enumerate() {
        let position = position as u32;
        let slot = match constant(index, file, site_byte, text) {
            Some(n) => ArgSlot::Const(n),
            None if call.actuals.iter().any(|a| a.position == position) => {
                ArgSlot::Pos(position)
            }
            None => ArgSlot::Unknown,
        };
        map.insert(position, slot);
    }
    // A test or an older fact may carry actuals without their text; the
    // typed position is still a receiver slot.
    for actual in &call.actuals {
        map.entry(actual.position)
            .or_insert(ArgSlot::Pos(actual.position));
    }
    let mut r = SlotResolver {
        index,
        previous,
        parser,
        file,
        site_byte,
        depth: 0,
        steps: 0,
        stack: Vec::new(),
    };
    r.template(id, &map)
}

struct SlotResolver<'a, 'b, 'p> {
    index: &'a Index<'b>,
    previous: &'a HashMap<MacroId, MacroId>,
    parser: &'p mut Parser,
    file: usize,
    site_byte: u32,
    depth: u8,
    steps: u32,
    stack: Vec<MacroId>,
}

const MAX_SLOT_DEPTH: u8 = 16;
const MAX_SLOT_STEPS: u32 = 1024;

impl SlotResolver<'_, '_, '_> {
    fn step(&mut self) -> Option<()> {
        self.steps += 1;
        (self.steps <= MAX_SLOT_STEPS).then_some(())
    }

    fn template(&mut self, id: MacroId, map: &ArgMap) -> Option<(FieldTemplate, bool)> {
        self.step()?;
        if self.depth >= MAX_SLOT_DEPTH || self.stack.contains(&id) {
            return None;
        }
        self.depth += 1;
        self.stack.push(id);
        let result = self.in_body(id, map);
        self.stack.pop();
        self.depth -= 1;
        let (target, mut transparent) = result?;
        // Every guarded alternative of the name must call the same slot;
        // transparency only has to hold on all of them.
        let mut cursor = self.previous.get(&id).copied();
        while let Some(alternative) = cursor {
            let (other, other_transparent) = self.template(alternative, map)?;
            if other != target {
                return None;
            }
            transparent &= other_transparent;
            cursor = self.previous.get(&alternative).copied();
        }
        Some((target, transparent))
    }

    fn in_body(&mut self, id: MacroId, map: &ArgMap) -> Option<(FieldTemplate, bool)> {
        let m = &self.index.macros[id.0][id.1];
        let (tree, text) = body_tree(m, self.parser)?;
        let body = body_node(&tree)?;
        let locals = crate::locals::collect("c", &tree, text.as_bytes());
        let mut out: Option<(FieldTemplate, bool)> = None;
        let mut pending = vec![body];
        while let Some(n) = pending.pop() {
            if skipped(n) {
                continue;
            }
            if n.kind() == "call_expression" {
                let mut found = self.field_call(n, m, &text, &locals, map, body);
                if found.is_none()
                    && let Some((t, eval)) = self.wrapper(n, m, &text, map, body)
                {
                    found = Some((t, eval));
                }
                if let Some((target, eval)) = found {
                    if out.as_ref().is_some_and(|(other, _)| *other != target) {
                        return None;
                    }
                    let transparent = eval && out.as_ref().is_none_or(|(_, t)| *t);
                    out = Some((target, transparent));
                }
                // An outer macro may discard its arguments.
                continue;
            }
            let mut cursor = n.walk();
            pending.extend(n.named_children(&mut cursor));
        }
        out
    }

    /// A call through a nested macro whose replacement list owns the
    /// slot. Its arguments are re-mapped: only a formal of this body at a
    /// position the outer invocation bound keeps a position or constant.
    fn wrapper(
        &mut self,
        call: Node,
        m: &FnMacro,
        text: &str,
        map: &ArgMap,
        body: Node,
    ) -> Option<(FieldTemplate, bool)> {
        let f = call.child_by_field_name("function")?;
        if f.kind() != "identifier" {
            return None;
        }
        let name = &text[f.byte_range()];
        let Some(Binding::Function(child)) =
            self.index.lookup(self.file, self.site_byte, name)
        else {
            return None;
        };
        let child_macro = &self.index.macros[child.0][child.1];
        if child_macro.variadic {
            // A variadic wrapper needs width arithmetic this pass does not
            // do.
            return None;
        }
        let args = call.child_by_field_name("arguments")?;
        let mut slots = Vec::new();
        let mut c = args.walk();
        for arg in args.named_children(&mut c) {
            if arg.kind() == "comment" {
                continue;
            }
            slots.push(self.argument(arg, m, text, map)?);
        }
        if slots.len() != child_macro.params.len() {
            return None;
        }
        let child_map: ArgMap = slots
            .into_iter()
            .enumerate()
            .map(|(i, s)| (i as u32, s))
            .collect();
        let (target, inner) = self.template(child, &child_map)?;
        Some((target, inner && sole_expression(body, call)))
    }

    /// One wrapper argument, resolved in the enclosing body's mapping.
    fn argument(
        &mut self,
        arg: Node,
        m: &FnMacro,
        text: &str,
        map: &ArgMap,
    ) -> Option<ArgSlot> {
        let arg = unwrap_parens(arg);
        match arg.kind() {
            "number_literal" | "parenthesized_expression" => constant(
                self.index,
                self.file,
                self.site_byte,
                &text[arg.byte_range()],
            )
            .map(ArgSlot::Const),
            "identifier" => {
                let name = &text[arg.byte_range()];
                if let Some(position) = m.params.iter().position(|p| p == name) {
                    return Some(*map.get(&(position as u32))?);
                }
                Some(
                    constant(self.index, self.file, self.site_byte, name)
                        .map_or(ArgSlot::Unknown, ArgSlot::Const),
                )
            }
            _ => Some(ArgSlot::Unknown),
        }
    }

    fn field_call(
        &mut self,
        call: Node,
        m: &FnMacro,
        text: &str,
        locals: &[cgg_core::LocalBinding],
        map: &ArgMap,
        body: Node,
    ) -> Option<(FieldTemplate, bool)> {
        let f = unwrap_parens(call.child_by_field_name("function")?);
        let (f, subscript) = match f.kind() {
            "field_expression" => (f, None),
            "subscript_expression" => (
                unwrap_parens(f.child_by_field_name("argument")?),
                Some(f.child_by_field_name("index")?),
            ),
            _ => return None,
        };
        if f.kind() != "field_expression" {
            return None;
        }
        let receiver = f.child_by_field_name("argument")?;
        let arg = unwrap_parens(receiver);
        if arg.kind() != "identifier" {
            return None;
        }
        let name = &text[arg.byte_range()];
        let position = m.params.iter().position(|p| p == name)?;
        if m.variadic && position + 1 == m.params.len() {
            return None;
        }
        let byte = arg.start_byte() as u32;
        if locals
            .iter()
            .any(|b| b.name == name && b.start_byte <= byte && byte < b.end_byte)
        {
            return None;
        }
        let ArgSlot::Pos(position) = map.get(&(position as u32))? else {
            return None;
        };
        let field = f.child_by_field_name("field")?;
        let field = &text[field.byte_range()];
        if m.params.iter().any(|p| p == field) {
            return None;
        }
        let arrow = match f
            .child_by_field_name("operator")?
            .utf8_text(text.as_bytes())
            .ok()?
        {
            "->" => true,
            "." => false,
            _ => return None,
        };
        let index = match subscript {
            Some(n) => self.index_of(n, m, text, locals, map),
            None => None,
        };
        Some((
            FieldTemplate {
                position: *position,
                field: field.into(),
                arrow,
                parenthesized: receiver != arg,
                array: subscript.is_some(),
                index,
            },
            subscript.is_none() && sole_call(body, call),
        ))
    }

    fn index_of(
        &mut self,
        n: Node,
        m: &FnMacro,
        text: &str,
        locals: &[cgg_core::LocalBinding],
        map: &ArgMap,
    ) -> Option<u32> {
        let n = unwrap_parens(n);
        match n.kind() {
            "number_literal" => {
                constant(self.index, self.file, self.site_byte, &text[n.byte_range()])
            }
            "identifier" => {
                let name = &text[n.byte_range()];
                let Some(position) = m.params.iter().position(|p| p == name) else {
                    return constant(self.index, self.file, self.site_byte, name);
                };
                if locals.iter().any(|b| {
                    b.name == name
                        && b.start_byte <= n.start_byte() as u32
                        && (n.start_byte() as u32) < b.end_byte
                }) {
                    return None;
                }
                match map.get(&(position as u32))? {
                    ArgSlot::Const(v) => Some(*v),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

/// A literal index, or an identifier that is exactly an object macro
/// with a literal replacement. Empty and oversized values are not one.
fn constant(index: &Index<'_>, file: usize, byte: u32, text: &str) -> Option<u32> {
    let text = text.trim();
    if let Some(n) = cgg_core::indirect_c::slot_index(text) {
        return Some(n);
    }
    if !text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return None;
    }
    cgg_core::indirect_c::slot_index(index.object(file, byte, text)?)
}
fn unwrap_parens(mut n: Node) -> Node {
    for _ in 0..8 {
        if n.kind() != "parenthesized_expression" {
            break;
        }
        match n.named_child(0) {
            Some(inner) => n = inner,
            None => break,
        }
    }
    n
}

/// The replacement list body is exactly `call` (parentheses around it are
/// kept syntactically inert) and the call itself takes no arguments.
fn sole_call(body: Node, call: Node) -> bool {
    if call
        .child_by_field_name("arguments")
        .is_some_and(|a| a.named_child_count() != 0)
    {
        return false;
    }
    let Some(stmt) = sole_named_child(body) else {
        return false;
    };
    let Some(expr) =
        sole_named_child(stmt).filter(|_| stmt.kind() == "expression_statement")
    else {
        return false;
    };
    unwrap_parens(expr) == call
}

/// The replacement list is exactly `call` (arguments allowed).
fn sole_expression(body: Node, call: Node) -> bool {
    let Some(stmt) = sole_named_child(body) else {
        return false;
    };
    let Some(expr) =
        sole_named_child(stmt).filter(|_| stmt.kind() == "expression_statement")
    else {
        return false;
    };
    unwrap_parens(expr) == call
}

fn sole_named_child(node: Node<'_>) -> Option<Node<'_>> {
    let mut c = node.walk();
    let mut named = node.named_children(&mut c);
    let first = named.next()?;
    named.next().is_none().then_some(first)
}

fn skipped(n: Node) -> bool {
    matches!(
        n.kind(),
        "sizeof_expression"
            | "alignof_expression"
            | "generic_expression"
            | "typeof_specifier"
            | "function_definition"
    )
}

/// `m`'s replacement list parsed as a statement in a function body, with
/// its text. `None` when empty, oversized, errorful, or using a token
/// whose syntactic role cannot be kept without expansion.
fn body_tree(m: &FnMacro, parser: &mut Parser) -> Option<(tree_sitter::Tree, String)> {
    if m.body.len() > MAX_EXPANSION_BYTES {
        return None;
    }
    let mut text = String::with_capacity(m.body.len() + 28);
    text.push_str("void cgg_macro(void) {\n");
    // C splices physical lines before lexing, even inside an identifier.
    let mut rest = m.body.as_str();
    while let Some(i) = rest.find('\\') {
        text.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        if let Some(tail) = rest
            .strip_prefix("\r\n")
            .or_else(|| rest.strip_prefix('\n'))
        {
            rest = tail;
        } else {
            text.push('\\');
        }
    }
    text.push_str(rest);
    text.push_str("\n;\n}");
    if text.contains('#') {
        // `#param` contributes a string literal, never a call. Preserve
        // that syntactic role without substituting invocation arguments.
        let tokens = lex(&text)?;
        let mut tokens = tokens.into_iter();
        let mut parsed = String::with_capacity(text.len());
        while let Some(token) = tokens.next() {
            match token {
                Tok::Other("##") => return None,
                Tok::Other("#") => {
                    if !matches!(tokens.find(|t| *t != Tok::Ws), Some(Tok::Ident(p)) if m.params.iter().any(|name| name == p))
                    {
                        return None;
                    }
                    parsed.push_str("\"\"");
                }
                Tok::Ws => parsed.push(' '),
                Tok::Ident(s) | Tok::Other(s) => parsed.push_str(s),
            }
        }
        text = parsed;
    }
    let tree = parser.parse(&text, None)?;
    if tree.root_node().has_error() || crate::exceeds_depth(&tree, 4000) {
        return None;
    }
    Some((tree, text))
}

fn body_node(tree: &tree_sitter::Tree) -> Option<Node<'_>> {
    tree.root_node()
        .named_child(0)
        .and_then(|n| n.child_by_field_name("body"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cgg_core::facts::CMacroDirective;
    use cgg_core::indirect_c::{
        CCallbackArg, CCallbackSite, CFieldStore, CMacroActual, CMacroCall,
    };

    fn macro_with(body: &str) -> FnMacro {
        FnMacro {
            name: "M".into(),
            params: vec!["state".into(), "other".into()],
            body: body.into(),
            ..Default::default()
        }
    }

    fn test_call(args: &[&str], typed: &[u32]) -> CMacroCall {
        CMacroCall {
            macro_name: "M".into(),
            args: args.iter().map(|s| (*s).to_string()).collect(),
            actuals: typed
                .iter()
                .map(|p| CMacroActual {
                    position: *p,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    fn template_full(
        macros: &[Vec<FnMacro>],
        objects: &[(&str, &str)],
        id: MacroId,
        call: &CMacroCall,
        previous: &HashMap<MacroId, MacroId>,
    ) -> Option<(FieldTemplate, bool)> {
        let mut names: HashMap<&str, Vec<Definition>> = HashMap::new();
        for (f, ms) in macros.iter().enumerate() {
            for (i, m) in ms.iter().enumerate() {
                names.entry(&m.name).or_default().push(Definition {
                    file: f,
                    byte: m.start_byte,
                    binding: Binding::Function((f, i)),
                    ready_at: Some(m.start_byte),
                    arm: m.preproc_arm,
                });
            }
        }
        let mut objects_map: HashMap<&str, Vec<ObjectDef>> = HashMap::new();
        for (name, value) in objects {
            objects_map.entry(name).or_default().push(ObjectDef {
                file: 0,
                byte: 5,
                value: Some(value),
                conditional: false,
            });
        }
        let index = Index {
            names,
            includes: (0..macros.len()).map(|_| Vec::new()).collect(),
            macros,
            objects: objects_map,
        };
        let mut p = Parser::new();
        p.set_language(&tree_sitter_c::LANGUAGE.into()).unwrap();
        let previous = previous.clone();
        field_template(&index, id, &previous, 0, 100, call, &mut p)
    }

    fn fields(body: &str) -> Vec<(u32, String, bool)> {
        let macros = vec![vec![macro_with(body)]];
        let call = test_call(&["state", "other"], &[0, 1]);
        template_full(&macros, &[], (0, 0), &call, &HashMap::new())
            .into_iter()
            .map(|(t, _)| (t.position, t.field, t.arrow))
            .collect()
    }

    fn transparent(body: &str) -> bool {
        let macros = vec![vec![macro_with(body)]];
        let call = test_call(&["state", "other"], &[0, 1]);
        template_full(&macros, &[], (0, 0), &call, &HashMap::new())
            .is_some_and(|(_, t)| t)
    }

    #[test]
    fn only_a_whole_sole_member_call_is_transparent() {
        assert!(transparent("state->handler()"));
        assert!(transparent("((state)->handler())"));
        assert!(transparent("state.handler()"));
        assert!(!transparent("state->handler(other)"));
        assert!(!transparent("other(state->handler())"));
        assert!(!transparent("do { state->handler(); } while (0)"));
        assert!(!transparent("state->handler(); other->handler()"));
        assert!(!transparent("(void)state->handler()"));
    }

    #[test]
    fn only_a_member_call_on_a_formal_is_a_field_target() {
        assert_eq!(
            fields("(((state)->handler)(state))"),
            [(0, "handler".into(), true)]
        );
        assert_eq!(
            fields("(state.handler(other))"),
            [(0, "handler".into(), false)]
        );
        assert!(fields("other(state.handler())").is_empty());
        assert!(fields("state->other()").is_empty());
        assert!(fields("state->handler(); other->handler()").is_empty());
        assert!(fields("(get())->handler()").is_empty());
        assert_eq!(fields("(other)->handler()"), [(1, "handler".into(), true)]);
        assert!(fields("(third)->handler()").is_empty());
        assert_eq!(
            fields("state->other_handler()"),
            [(0, "other_handler".into(), true)]
        );
        assert!(fields("sizeof(state->handler())").is_empty());
    }

    #[test]
    fn an_array_element_slot_needs_a_constant_index() {
        let macros = vec![vec![macro_with("(((state)->steps[1])(state))")]];
        let call = test_call(&["state"], &[0]);
        let (t, transparent) =
            template_full(&macros, &[], (0, 0), &call, &HashMap::new()).unwrap();
        assert!(t.array);
        assert_eq!(t.index, Some(1));
        assert!(!transparent);
        let macros = vec![vec![macro_with("(((state)->steps[other])(state))")]];
        let (t, _) = template_full(&macros, &[], (0, 0), &call, &HashMap::new()).unwrap();
        assert!(t.array);
        assert_eq!(t.index, None);
    }

    #[test]
    fn a_wrapper_macro_substitutes_a_constant_object_index() {
        let caller = FnMacro {
            name: "LAST".into(),
            params: vec!["o".into(), "n".into()],
            body: "CALL(o, SECOND, n)".into(),
            ..Default::default()
        };
        let inner = FnMacro {
            name: "CALL".into(),
            params: vec!["o".into(), "i".into(), "n".into()],
            body: "(((o)->steps[i])(n))".into(),
            ..Default::default()
        };
        let macros = vec![vec![caller, inner]];
        let call = test_call(&["o", "0"], &[0]);
        let (t, _) =
            template_full(&macros, &[("SECOND", "1")], (0, 0), &call, &HashMap::new())
                .unwrap();
        assert_eq!(
            (t.position, t.field.as_str(), t.array, t.index),
            (0, "steps", true, Some(1))
        );
        // Not a constant: the element is unknown, but the slot is kept.
        let variable = FnMacro {
            name: "LAST".into(),
            params: vec!["o".into(), "n".into()],
            body: "CALL(o, n, n)".into(),
            ..Default::default()
        };
        let macros = vec![vec![variable, inner_named("CALL")]];
        let unknown = test_call(&["o", "j"], &[0]);
        let (t, _) =
            template_full(&macros, &[], (0, 0), &unknown, &HashMap::new()).unwrap();
        assert!(t.array);
        assert_eq!(t.index, None);
    }

    fn inner_named(name: &str) -> FnMacro {
        FnMacro {
            name: name.into(),
            params: vec!["o".into(), "i".into(), "n".into()],
            body: "(((o)->steps[i])(n))".into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_local_shadowing_the_formal_drops_the_target() {
        assert!(
            fields("do { int (*state)(void) = 0; (state)->handler(); } while (0)")
                .is_empty()
        );
    }

    #[test]
    fn guarded_alternatives_must_agree_on_position_field_and_operator() {
        let mut a = macro_with("((state)->handler(state))");
        a.start_byte = 0;
        a.conditional = true;
        a.guard_end = Some(1);
        let mut b = macro_with("((state)->handler(state))");
        b.start_byte = 10;
        b.conditional = true;
        b.guard_end = Some(11);
        assert_eq!(
            expand_one(vec![a, b.clone()], 100),
            [(100, "handler".into(), true)]
        );
        let mut c = b;
        c.body = "(state.handler(state))".into();
        assert!(
            expand_one(vec![macro_with("((state)->handler(state))"), c], 100).is_empty()
        );
    }

    /// One C file with the given definitions, stores and one invocation.
    fn run(
        macros: Vec<FnMacro>,
        call: CMacroCall,
        stores: Vec<CFieldStore>,
    ) -> Vec<CFieldSite> {
        let mut facts =
            FileFacts::new(cgg_core::FileId(0), std::path::PathBuf::from("a.c"), "c");
        let mut cf = cgg_core::indirect_c::CIndirectFacts::default();
        cf.stores = stores;
        cf.macro_calls.push(call);
        facts.c_indirect = Some(Box::new(cf));
        let mut files = vec![&mut facts];
        expand(&mut files, &[macros], true);
        facts.c_indirect.as_ref().unwrap().sites.clone()
    }

    fn expand_one(macros: Vec<FnMacro>, site: u32) -> Vec<(u32, String, bool)> {
        run(
            macros,
            CMacroCall {
                macro_name: "M".into(),
                args: Vec::new(),
                site_byte: site,
                site_line: 1,
                actuals: vec![CMacroActual {
                    position: 0,
                    ..Default::default()
                }],
                included_owner: None,
            },
            Vec::new(),
        )
        .into_iter()
        .map(|s| (site, s.field, s.arrow))
        .collect()
    }

    fn expand_store(
        body: &str,
        address_of: bool,
        store: (u32, &str, bool, bool),
    ) -> Option<u32> {
        let (byte, field, arrow, shadowed) = store;
        let sites = run(
            vec![macro_with(body)],
            CMacroCall {
                macro_name: "M".into(),
                args: Vec::new(),
                site_byte: 100,
                site_line: 1,
                actuals: vec![CMacroActual {
                    position: 0,
                    address_of,
                    local_store: Some(byte),
                    ..Default::default()
                }],
                included_owner: None,
            },
            vec![CFieldStore {
                field: field.into(),
                arrow,
                shadowed,
                site_byte: byte,
                ..Default::default()
            }],
        );
        assert_eq!(sites.len(), 1);
        sites[0].local_store
    }

    #[test]
    fn a_sole_member_call_keeps_the_preceding_local_store() {
        assert_eq!(
            expand_store("(state)->handler()", true, (50, "handler", false, false)),
            Some(50)
        );
        assert_eq!(
            expand_store("((state)->handler())", true, (50, "handler", false, false)),
            Some(50)
        );
        assert_eq!(
            expand_store("(state.handler())", false, (50, "handler", false, false)),
            Some(50)
        );
    }

    #[test]
    fn a_nontransparent_or_mismatching_store_falls_back_to_pooling() {
        // Another member, a shadowed value, the wrong operator shape, or a
        // macro that does more than this call leave the site unreduced.
        assert_eq!(
            expand_store("(state)->handler()", true, (50, "other", false, false)),
            None
        );
        assert_eq!(
            expand_store("(state)->handler()", true, (50, "handler", false, true)),
            None
        );
        assert_eq!(
            expand_store("(state)->handler()", true, (50, "handler", true, false)),
            None
        );
        assert_eq!(
            expand_store("(state)->handler()", false, (50, "handler", false, false)),
            None
        );
        assert_eq!(
            expand_store(
                "(void)((state)->handler())",
                true,
                (50, "handler", false, false)
            ),
            None
        );
        assert_eq!(
            expand_store("(state)->handler(0)", true, (50, "handler", false, false)),
            None
        );
    }

    #[test]
    fn guarded_alternatives_must_agree_on_transparency() {
        let guarded = |body: &str, start: u32| {
            let mut m = macro_with(body);
            m.start_byte = start;
            m.conditional = true;
            m.guard_end = Some(start + 1);
            m
        };
        let call = CMacroCall {
            macro_name: "M".into(),
            args: Vec::new(),
            site_byte: 100,
            site_line: 1,
            actuals: vec![CMacroActual {
                position: 0,
                address_of: true,
                local_store: Some(50),
                ..Default::default()
            }],
            included_owner: None,
        };
        let store = CFieldStore {
            field: "handler".into(),
            site_byte: 50,
            ..Default::default()
        };
        let both = run(
            vec![
                guarded("(state)->handler()", 0),
                guarded("((state)->handler())", 10),
            ],
            call.clone(),
            vec![store.clone()],
        );
        assert_eq!(both.len(), 1);
        assert_eq!(both[0].local_store, Some(50));
        let mixed = run(
            vec![
                guarded("(state)->handler()", 0),
                guarded("(state)->handler(0)", 10),
            ],
            call,
            vec![store],
        );
        assert_eq!(mixed.len(), 1);
        assert_eq!(mixed[0].local_store, None);
    }

    fn named(body: &str, name: &str, params: &[&str]) -> FnMacro {
        FnMacro {
            name: name.into(),
            params: params.iter().map(|p| p.to_string()).collect(),
            body: body.into(),
            ..Default::default()
        }
    }

    fn run_callback(
        macros: Vec<FnMacro>,
        directives: Vec<CMacroDirective>,
        args: Vec<CCallbackArg>,
        sites: Vec<CCallbackSite>,
    ) -> (Vec<CCallbackArg>, Vec<CCallbackSite>) {
        let mut facts =
            FileFacts::new(cgg_core::FileId(0), std::path::PathBuf::from("a.c"), "c");
        let mut cf = cgg_core::indirect_c::CIndirectFacts::default();
        cf.callback_args = args;
        cf.callback_sites = sites;
        facts.c_macro_directives = directives;
        facts.c_indirect = Some(Box::new(cf));
        let mut files = vec![&mut facts];
        expand(&mut files, &[macros], true);
        let cf = facts.c_indirect.as_ref().unwrap();
        (cf.callback_args.clone(), cf.callback_sites.clone())
    }

    fn forwarded(
        macros: Vec<FnMacro>,
        callee: &str,
        value: &str,
        position: u32,
    ) -> Vec<(String, u32)> {
        let (args, _) = run_callback(
            macros,
            Vec::new(),
            vec![CCallbackArg {
                callee: callee.into(),
                position,
                value: value.into(),
                site_byte: 100,
                ..Default::default()
            }],
            Vec::new(),
        );
        args.into_iter()
            .filter(|a| a.from_macro)
            .map(|a| (a.callee, a.position))
            .collect()
    }

    #[test]
    fn a_forwarded_formal_keeps_its_terminal_slot() {
        assert_eq!(
            forwarded(vec![macro_with("run(other, state)")], "M", "fn", 0),
            [("run".into(), 1)]
        );
        assert_eq!(
            forwarded(vec![macro_with("run(state)")], "M", "fn", 0),
            [("run".into(), 0)]
        );
        // The formal may only fill the slot, not be the callee.
        assert!(forwarded(vec![macro_with("state(other)")], "M", "fn", 0).is_empty());
    }

    #[test]
    fn dropped_pasted_and_stringified_formals_do_not_transfer() {
        assert!(forwarded(vec![macro_with("0")], "M", "fn", 0).is_empty());
        assert!(forwarded(vec![macro_with("run(#state)")], "M", "fn", 0).is_empty());
        assert_eq!(
            forwarded(vec![macro_with("run(#state, state)")], "M", "fn", 0),
            [("run".into(), 1)]
        );
        assert_eq!(
            forwarded(vec![macro_with("run(&state)")], "M", "fn", 0),
            [("run".into(), 0)]
        );
    }

    #[test]
    fn a_local_or_formal_shadowing_the_target_stops_the_transfer() {
        assert!(
            forwarded(
                vec![macro_with(
                    "do { int (*run)(int) = 0; run(state); } while (0)"
                )],
                "M",
                "fn",
                0
            )
            .is_empty()
        );
        assert!(
            forwarded(
                vec![named("cb(state)", "M", &["cb", "state"])],
                "M",
                "fn",
                0
            )
            .is_empty()
        );
    }

    #[test]
    fn a_parenthesized_comma_stays_one_slot_and_keeps_only_its_value() {
        let macros = vec![named("invoke(#a, (b))", "M", &["a", "b"])];
        assert_eq!(forwarded(macros, "M", "fn", 1), [("invoke".into(), 1)]);

        // `(a, b)` as an argument contributes the value `b` only.
        let pair = vec![named("invoke(x, (a, b))", "M", &["a", "b"])];
        assert!(forwarded(pair, "M", "fn", 0).is_empty());
        let last = vec![named("invoke(x, (a, b))", "M", &["a", "b"])];
        assert_eq!(forwarded(last, "M", "fn", 1), [("invoke".into(), 1)]);

        // Through a parenthesized-comma macro used as an argument.
        let nested = vec![
            named("invoke(ONE(a, b))", "M", &["a", "b"]),
            named("(a, b)", "ONE", &["a", "b"]),
        ];
        assert_eq!(forwarded(nested, "M", "fn", 1), [("invoke".into(), 0)]);
    }

    #[test]
    fn a_call_in_a_discarded_argument_does_not_transfer() {
        let dropping = vec![
            named("(DROP(sink(state)), sink(other))", "M", &["state", "other"]),
            named("0", "DROP", &["state"]),
        ];
        assert!(forwarded(dropping, "M", "fn", 0).is_empty());

        // Once the outer macro uses the argument, the nested call runs.
        let keeping = vec![
            named("(DROP(sink(state)), sink(other))", "M", &["state", "other"]),
            named("state", "DROP", &["state"]),
        ];
        assert_eq!(forwarded(keeping, "M", "fn", 0), [("sink".into(), 0)]);
    }

    #[test]
    fn an_untracked_leading_macro_still_shifts_the_later_slot() {
        // `TWO` expands to two arguments, so `state` is argument two.
        let macros = vec![
            named("sink(TWO(0), state)", "M", &["state"]),
            named("0,0", "TWO", &["x"]),
        ];
        assert_eq!(forwarded(macros, "M", "fn", 0), [("sink".into(), 2)]);
    }

    #[test]
    fn a_nested_guarded_helper_must_also_agree() {
        let guarded = |name: &str, body: &str, start: u32| {
            let mut m = named(body, name, &["state"]);
            m.start_byte = start;
            m.conditional = true;
            m.guard_end = Some(start + 1);
            m
        };
        let sink = vec![
            named("sink(H(state))", "M", &["state"]),
            guarded("H", "sink(state)", 10),
            guarded("H", "other(state)", 20),
        ];
        assert!(forwarded(sink, "M", "fn", 0).is_empty());
        let agree = vec![
            named("sink(H(state))", "M", &["state"]),
            guarded("H", "(sink(state))", 10),
            guarded("H", "sink((state))", 20),
        ];
        assert_eq!(forwarded(agree, "M", "fn", 0), [("sink".into(), 0)]);
    }

    #[test]
    fn nested_identity_and_guarded_alternatives_forward() {
        let chain = vec![
            macro_with("PASS(state)"),
            named("run(state)", "PASS", &["state"]),
        ];
        assert_eq!(forwarded(chain, "M", "fn", 0), [("run".into(), 0)]);

        let guarded = |body: &str, start: u32| {
            let mut m = macro_with(body);
            m.start_byte = start;
            m.conditional = true;
            m.guard_end = Some(start + 1);
            m
        };
        assert_eq!(
            forwarded(
                vec![guarded("run(state)", 0), guarded("run((state))", 10)],
                "M",
                "fn",
                0
            ),
            [("run".into(), 0)]
        );
        assert!(
            forwarded(
                vec![guarded("run(state)", 0), guarded("other(state)", 10)],
                "M",
                "fn",
                0
            )
            .is_empty()
        );
    }

    /// The `__STDC_VERSION__ >= 199901L` optional-argument helper shape.
    fn run_test_macros() -> Vec<FnMacro> {
        vec![
            named(
                "Run(FIRST(__VA_ARGS__), SECOND(__VA_ARGS__))",
                "RUN",
                &["__VA_ARGS__"],
            ),
            named(
                "FIRST_HELPER(__VA_ARGS__, throwaway)",
                "FIRST",
                &["__VA_ARGS__"],
            ),
            named("(first), #first", "FIRST_HELPER", &["first", "__VA_ARGS__"]),
            named(
                "SECOND_HELPER(__VA_ARGS__, __LINE__, throwaway)",
                "SECOND",
                &["__VA_ARGS__"],
            ),
            named(
                "(second)",
                "SECOND_HELPER",
                &["first", "second", "__VA_ARGS__"],
            ),
        ]
        .into_iter()
        .map(|mut m| {
            m.variadic = m.params.last().is_some_and(|p| p == "__VA_ARGS__");
            m
        })
        .collect()
    }

    #[test]
    fn the_c99_first_variadic_argument_helper_forwards_to_the_first_slot() {
        assert_eq!(
            forwarded(run_test_macros(), "RUN", "test_fn", 0),
            [("Run".into(), 0)]
        );
    }

    #[test]
    fn only_the_first_variadic_actual_is_positioned() {
        assert!(forwarded(run_test_macros(), "RUN", "test_fn", 1).is_empty());
    }

    #[test]
    fn conditional_helpers_require_coactivation_and_known_headers() {
        let run_arms = |helper_arm: Option<u32>, missing: bool| {
            let mut outer = named("sink(H(state))", "M", &["state"]);
            outer.preproc_arm = Some(1);
            outer.conditional = true;
            outer.guard_end = Some(2);
            let mut helper = named("sink(state)", "H", &["state"]);
            helper.preproc_arm = helper_arm;
            helper.conditional = true;
            helper.guard_end = None;
            let macros = vec![outer, helper];
            let mut facts =
                FileFacts::new(cgg_core::FileId(0), std::path::PathBuf::from("a.c"), "c");
            if missing {
                facts.imports.push(cgg_core::ImportRecord {
                    kind: "include".into(),
                    path: "missing.h".into(),
                    alias: String::new(),
                    site_line: 1,
                    site_byte: 0,
                    scope: None,
                });
            }
            let mut cf = cgg_core::indirect_c::CIndirectFacts::default();
            cf.callback_args.push(CCallbackArg {
                callee: "M".into(),
                position: 0,
                value: "fn".into(),
                site_byte: 100,
                ..Default::default()
            });
            facts.c_indirect = Some(Box::new(cf));
            let mut files = vec![&mut facts];
            expand(&mut files, &[macros], true);
            facts.c_indirect.unwrap().callback_args
        };
        // A sibling `#if` arm is not proof of co-activation.
        let apart = run_arms(Some(2), false);
        assert!(apart.iter().all(|a| !a.from_macro));
        assert!(run_arms(Some(1), true).iter().all(|a| !a.from_macro));
        let same = run_arms(Some(1), false);
        let fwd: Vec<_> = same
            .iter()
            .filter(|a| a.from_macro)
            .map(|a| (&a.callee, a.position))
            .collect();
        assert_eq!(fwd, [(&"sink".to_string(), 0)]);
    }

    #[test]
    fn a_macro_rewritten_value_or_callback_spelling_is_suppressed() {
        let object = CMacroDirective::Object {
            name: "good".into(),
            byte: 0,
            value: String::new(),
        };
        let (args, sites) = run_callback(
            vec![macro_with("run(state)")],
            vec![object.clone()],
            vec![
                CCallbackArg {
                    callee: "M".into(),
                    position: 0,
                    value: "good".into(),
                    site_byte: 100,
                    ..Default::default()
                },
                CCallbackArg {
                    callee: "M".into(),
                    position: 0,
                    value: "real".into(),
                    site_byte: 100,
                    ..Default::default()
                },
            ],
            vec![CCallbackSite {
                name: "good".into(),
                position: 0,
                owner_byte: 0,
                site_byte: 100,
                ..Default::default()
            }],
        );
        assert_eq!(args.len(), 1);
        assert_eq!(args[0].value, "real");
        assert!(sites.is_empty());
    }
}
