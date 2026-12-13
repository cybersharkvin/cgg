//! C template instance declarations.
//!
//! A file meant to be `#include`d several times with a different name
//! builder is a template. `xmltok_impl.c` spells every function
//! `PREFIX(contentTok)(…)`; the includer says
//! `#define PREFIX(ident) normal_##ident` before the include, so the
//! preprocessor makes `normal_contentTok`. Without expansion those
//! functions exist nowhere in the graph and every call written as
//! `PREFIX(scanRef)` is unresolved.
//!
//! The pass runs after ordinary resolution and before indirect dispatch:
//!
//! * an exact quoted `#include` resolves to a file with template
//!   definitions;
//! * the one-parameter literal token-paste macro in effect at the include
//!   point pastes each definition's identifier, or the template's own
//!   `#ifndef PREFIX` / `#define PREFIX(ident) ident` default applies;
//! * the definition's enclosing `#ifdef` arms must not be definitely off
//!   at the include point (`XML_TOK_IMPL_C` is the usual witness);
//! * calls written `PREFIX(scanRef)(…)` inside the template become edges
//!   to the same instance's `…_scanRef`, never to another prefix.
//!
//! Node spans are physical template spans; the includer and template
//! `FileId`s together with the expanded name and signature are the stable
//! identity, so a comment moving either file does not move the id. Neither
//! the generated definitions nor their edges are fed back into ordinary
//! span/name resolution.
//!
//! A file that no include reaches mints nothing, and so does an include
//! whose builder is ambiguous or whose enclosing arms are definitely
//! inactive. Repeated indistinguishable instances (the same template,
//! prefix and signature twice in one translation unit) collapse to one
//! node; distinct signatures sharing a name make the lookup ambiguous.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use cgg_core::{
    CallEdge, CallableNode, Confidence, DefRecord, FileFacts, Graph, Via,
    facts::{TemplateGate, TemplatePaste},
    graph::{CallableKind, SyntheticKind},
    ids::{CallableId, FileId, ResolverId},
};

/// Resolved generated functions, by the including file and expanded name.
///
/// The key is the includer, never the template: two translation units
/// instantiating the same template with the same prefix are distinct
/// functions. `None` from [`Self::get`] means absent *or* ambiguous
/// (several signatures under one name); nothing is guessed.
#[derive(Debug, Default)]
pub struct TemplateLookup {
    cells: HashMap<FileId, HashMap<String, Cell>>,
    /// Proven macro invocations in an included body, keyed by the exact
    /// include and physical invocation, never by a shared function span alone.
    field_owners: HashMap<(FileId, u32, u32), CallableId>,
}

#[derive(Clone, Copy, Debug)]
enum Cell {
    One(CallableId),
    Many,
}

impl TemplateLookup {
    pub fn field_owner(
        &self,
        includer: FileId,
        include_byte: u32,
        call_byte: u32,
    ) -> Option<CallableId> {
        self.field_owners
            .get(&(includer, include_byte, call_byte))
            .copied()
    }

    pub fn get(&self, file: FileId, expanded_name: &str) -> Option<CallableId> {
        match self.cells.get(&file)?.get(expanded_name) {
            Some(Cell::One(id)) => Some(*id),
            _ => None,
        }
    }

    /// Several variants of `expanded_name` exist in `file`.
    pub fn is_ambiguous(&self, file: FileId, expanded_name: &str) -> bool {
        matches!(
            self.cells.get(&file).and_then(|m| m.get(expanded_name)),
            Some(Cell::Many)
        )
    }

    /// Every unambiguous generated function.
    pub fn entries(&self) -> impl Iterator<Item = (FileId, &str, CallableId)> {
        self.cells.iter().flat_map(|(file, m)| {
            m.iter().filter_map(move |(name, cell)| match cell {
                Cell::One(id) => Some((*file, name.as_str(), *id)),
                Cell::Many => None,
            })
        })
    }

    pub fn len(&self) -> usize {
        self.cells
            .values()
            .flat_map(|m| m.values())
            .filter(|c| matches!(c, Cell::One(_)))
            .count()
    }

    fn set(&mut self, file: FileId, name: String, id: CallableId) {
        let m = self.cells.entry(file).or_default();
        match m.get_mut(&name) {
            None => {
                m.insert(name, Cell::One(id));
            }
            Some(Cell::One(prev)) if *prev != id => {
                m.insert(name, Cell::Many);
            }
            Some(_) => {}
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// What one materialization did, for the caller's audit and metrics.
#[derive(Debug, Default)]
pub struct TemplateMaterialization {
    pub lookup: TemplateLookup,
    pub nodes: usize,
    pub edges: usize,
    /// Definitions skipped because no builder applied, an arm was off, or
    /// the same identity already existed.
    pub skipped: usize,
    /// `(template FileId, call site byte, call spelling)` the direct
    /// edges replaced, so the pipeline can drop the unexpanded call from
    /// its unresolved audit.
    pub handled: Vec<(FileId, u32, String)>,
}

/// Mint one variant per template definition per active include site. See
/// the module documentation.
///
/// `allocate(language, identity, qualified_name, signature)` must return a
/// fresh stable id; `identity` encodes the including and template
/// `FileId`s and contains no source offsets.
pub fn materialize(
    graph: &mut Graph,
    files: &[FileFacts],
    mut allocate: impl FnMut(&str, &str, &str, &str) -> CallableId,
) -> TemplateMaterialization {
    let mut out = TemplateMaterialization::default();
    let templates: Vec<usize> = files
        .iter()
        .enumerate()
        .filter(|(_, f)| {
            f.language == "c" && f.definitions.iter().any(|d| d.template.is_some())
        })
        .map(|(i, _)| i)
        .collect();
    if templates.is_empty() {
        return out;
    }
    let mut by_path: HashMap<PathBuf, usize> = HashMap::new();
    for &i in &templates {
        by_path.insert(normalize(&files[i].path), i);
    }
    let resolver = ResolverId::new("template:instance");
    // (includer, template, expanded, signature) -> node. Repeated include
    // sites with the same identity are the same generated function.
    let mut minted: HashMap<(FileId, FileId, String, String), CallableId> =
        HashMap::new();
    let mut sealed: HashSet<(CallableId, CallableId, u32)> = HashSet::new();
    let mut macro_ids: Option<HashMap<(PathBuf, u32), CallableId>> = None;

    for (inc_i, inc) in files.iter().enumerate() {
        if inc.language != "c" || inc.template_includes.is_empty() {
            continue;
        }
        let dir = inc.path.parent().unwrap_or(Path::new(""));
        for site in &inc.template_includes {
            let Some(&tpl_i) = by_path.get(&normalize(&dir.join(&site.path))) else {
                continue;
            };
            if tpl_i == inc_i {
                continue;
            }
            let tpl = &files[tpl_i];
            // Replay only for actual template includes; copying every live
            // macro name at every quoted include makes ordinary C quadratic.
            let mut defined = HashSet::new();
            let mut undefined = HashSet::new();
            for event in inc
                .template_overrides
                .iter()
                .take_while(|e| e.byte < site.site_byte)
            {
                let name = event.name.as_str();
                match active_arm(event.arm, &site.branches) {
                    Some(false) => continue,
                    Some(true) if event.undef => {
                        defined.remove(name);
                        undefined.insert(name);
                    }
                    Some(true) => {
                        defined.insert(name);
                        undefined.remove(name);
                    }
                    None => {
                        defined.remove(name);
                        undefined.remove(name);
                    }
                }
            }
            if gates_off(&site.gates, &defined, &undefined) {
                continue;
            }
            // Expanded name -> generated node and the arms it lives in,
            // per site. Targets are matched by the builder in effect at
            // the call, not at the target's declaration.
            let mut instance: HashMap<String, Vec<(CallableId, Vec<(u32, u32)>)>> =
                HashMap::new();
            let mut owners: HashMap<u32, CallableId> = HashMap::new();
            for def in &tpl.definitions {
                let Some(info) = &def.template else { continue };
                // A definition's own arms must be provably enabled: an
                // unknown `#if CONFIG` cannot invent a variant.
                if !gates_on(&info.gates, &defined, &undefined) {
                    out.skipped += 1;
                    continue;
                }
                let from_include = builder_at(
                    inc,
                    site.site_byte,
                    &info.builder,
                    &site.branches,
                    &defined,
                    &undefined,
                );
                let Some(expanded) = expand(
                    tpl,
                    def.start_byte,
                    &info.builder,
                    &info.ident,
                    &def.preproc_branches,
                    &defined,
                    &from_include,
                ) else {
                    out.skipped += 1;
                    continue;
                };
                let signature = def.signature_hint.clone();
                let key = (inc.file, tpl.file, expanded.clone(), signature.clone());
                let id = if let Some(id) = minted.get(&key) {
                    out.skipped += 1;
                    *id
                } else {
                    let identity = identity(inc.file, tpl.file);
                    let id = allocate("c", &identity, &expanded, &signature);
                    minted.insert(key, id);
                    graph.add_callable(node(
                        &expanded,
                        def,
                        tpl,
                        inc,
                        site.site_line,
                        id,
                    ));
                    out.nodes += 1;
                    id
                };
                owners.insert(def.start_byte, id);
                instance
                    .entry(expanded.clone())
                    .or_default()
                    .push((id, def.preproc_branches.clone()));
                out.lookup.set(inc.file, expanded, id);
            }
            for call in inc
                .c_indirect
                .iter()
                .flat_map(|cf| &cf.included_sites)
                .filter(|c| c.include_byte == site.site_byte && c.template == tpl.path)
            {
                let Some(&src) = owners.get(&call.owner_byte) else {
                    continue;
                };
                let ids = macro_ids.get_or_insert_with(|| {
                    let by_file: HashMap<FileId, PathBuf> =
                        files.iter().map(|f| (f.file, f.path.clone())).collect();
                    graph
                        .callables
                        .values()
                        .filter(|n| {
                            n.language == "c" && n.attributes.iter().any(|a| a == "macro")
                        })
                        .filter_map(|n| {
                            Some(((by_file.get(&n.file)?.clone(), n.start_byte), n.id))
                        })
                        .collect::<HashMap<_, _>>()
                });
                let Some(&dst) = ids.get(&(call.macro_file.clone(), call.macro_byte))
                else {
                    continue;
                };
                out.lookup
                    .field_owners
                    .insert((inc.file, site.site_byte, call.site.site_byte), src);
                if sealed.insert((src, dst, call.site.site_byte)) {
                    graph.add_edge(CallEdge {
                        src,
                        dst,
                        site_line: call.site.site_line,
                        site_byte: call.site.site_byte,
                        confidence: Confidence::Medium,
                        via: Via::Direct,
                        resolver: resolver.clone(),
                        ..Default::default()
                    });
                    out.edges += 1;
                }
            }
            for call in &tpl.template_calls {
                // A dormant call (`#if 0`) never runs.
                if !gates_on(&call.gates, &defined, &undefined) {
                    continue;
                }
                let Some(src) = call.owner_byte.and_then(|b| owners.get(&b).copied())
                else {
                    continue;
                };
                let from_include = builder_at(
                    inc,
                    site.site_byte,
                    &call.builder,
                    &site.branches,
                    &defined,
                    &undefined,
                );
                let Some(expanded) = expand(
                    tpl,
                    call.site_byte,
                    &call.builder,
                    &call.ident,
                    &call.branches,
                    &defined,
                    &from_include,
                ) else {
                    continue;
                };
                let mut candidates =
                    instance.get(&expanded).into_iter().flatten().filter(
                        |(_, branches)| branches_compatible(&call.branches, branches),
                    );
                let Some(dst) = candidates.next().map(|(id, _)| *id) else {
                    continue;
                };
                // Two co-active definitions of one name are not one target.
                if candidates.next().is_some_and(|(next, _)| *next != dst) {
                    continue;
                }
                if !sealed.insert((src, dst, call.site_byte)) {
                    continue;
                }
                graph.add_edge(CallEdge {
                    src,
                    dst,
                    site_line: call.site_line,
                    site_byte: call.site_byte,
                    confidence: Confidence::Medium,
                    via: Via::Direct,
                    resolver: resolver.clone(),
                    ..Default::default()
                });
                out.edges += 1;
                out.handled
                    .push((tpl.file, call.site_byte, call.builder.clone()));
            }
        }
    }
    out
}

/// Expand `ident` with the builder in effect at `byte` of the template.
/// `None` when no builder applies or the result is not an identifier.
fn expand(
    tpl: &FileFacts,
    byte: u32,
    name: &str,
    ident: &str,
    branches: &[(u32, u32)],
    defined: &HashSet<&str>,
    from_include: &Builder<'_>,
) -> Option<String> {
    let effective = local_builder(tpl, byte, name, branches, defined, from_include)
        .unwrap_or_else(|| *from_include);
    let out = match effective {
        Builder::Paste(p) => format!("{}{}{}", p.prefix, ident, p.suffix),
        Builder::Identity if tpl.template_fallbacks.iter().any(|f| f == name) => {
            ident.to_string()
        }
        Builder::Identity | Builder::Ambiguous => return None,
    };
    is_ident(&out).then_some(out)
}

/// No shared conditional chain puts the call and the definition in
/// opposite arms. Chains only one side sits in are proven on by the
/// caller, so they do not conflict.
fn branches_compatible(call: &[(u32, u32)], def: &[(u32, u32)]) -> bool {
    call.iter().all(|(chain, index)| {
        def.iter()
            .find(|(c, _)| c == chain)
            .is_none_or(|(_, i)| i == index)
    })
}

/// Stable identity prefix: the two file ids, encoded with their type
/// prefix and a `-` separator (ids themselves never contain `-`).
fn identity(includer: FileId, template: FileId) -> String {
    format!("{includer}-{template}")
}

fn node(
    expanded: &str,
    def: &DefRecord,
    tpl: &FileFacts,
    inc: &FileFacts,
    site_line: u32,
    id: CallableId,
) -> CallableNode {
    let includer = path_text(inc);
    let template = path_text(tpl);
    CallableNode {
        id,
        qualified_name: expanded.to_string(),
        simple_name: expanded.to_string(),
        kind: CallableKind::Function,
        language: "c".into(),
        file: tpl.file,
        start_line: def.start_line,
        end_line: def.end_line,
        start_byte: def.start_byte,
        end_byte: def.end_byte,
        signature_hint: rewrite_signature(&def.signature_hint, def, expanded),
        synthetic: true,
        synthetic_kind: Some(SyntheticKind::Generated),
        attributes: vec![
            "synthetic".into(),
            "template-instance".into(),
            format!("template-includer:{includer}:{site_line}"),
            format!("template:{template}:{}", def.start_line),
        ],
        ..Default::default()
    }
}

fn path_text(f: &FileFacts) -> String {
    if f.tree_path.is_empty() {
        f.path.to_string_lossy().into_owned()
    } else {
        f.tree_path.clone()
    }
}

fn rewrite_signature(sig: &str, def: &DefRecord, expanded: &str) -> String {
    let Some(info) = &def.template else {
        return sig.to_string();
    };
    let spelled = format!("{}({})", info.builder, info.ident);
    sig.replacen(&spelled, expanded, 1)
}

#[derive(Clone, Copy)]
enum Builder<'a> {
    Paste(&'a TemplatePaste),
    /// The including file has no builder; use the template's identity
    /// default, if it has one.
    Identity,
    /// A function-like macro of that name is in effect but cannot be
    /// read as a literal paste, so the expansion is unknown.
    Ambiguous,
}

/// An earlier directive in an unrelated conditional might or might not
/// have taken effect. A sibling of an enclosing arm definitely did not.
fn active_arm(arm: Option<(u32, u32)>, branches: &[(u32, u32)]) -> Option<bool> {
    match arm {
        None => Some(true),
        Some((chain, arm)) => branches.iter().find(|b| b.0 == chain).map(|b| b.1 == arm),
    }
}

/// The builder in effect at `byte` of `inc`, from the last macro event of
/// that name before the site. An event in the site's own arm (or an
/// ancestor) is co-active; one in a sibling arm is not.
fn builder_at<'a>(
    inc: &'a FileFacts,
    byte: u32,
    name: &str,
    branches: &[(u32, u32)],
    defined: &HashSet<&str>,
    undefined: &HashSet<&str>,
) -> Builder<'a> {
    let mut last: Option<(u32, Builder<'a>)> = None;
    for e in &inc.template_overrides {
        if e.name != name || e.byte >= byte {
            continue;
        }
        let active = active_arm(e.arm, branches);
        if active == Some(false) || (e.identity && defined.contains(name)) {
            continue;
        }
        let b = match &e.pasted {
            _ if active.is_none() => Builder::Ambiguous,
            Some(p) => Builder::Paste(p),
            None if e.identity && !defined.contains(name) => Builder::Identity,
            // An `#undef` leaves the name empty, so a template default
            // may apply; an object definition stands in its place.
            None if !e.identity && !e.conditional && undefined.contains(name) => {
                Builder::Identity
            }
            None => Builder::Ambiguous,
        };
        if last.is_none_or(|(at, _)| e.byte > at) {
            last = Some((e.byte, b));
        }
    }
    match last {
        Some((_, b)) => b,
        None => Builder::Identity,
    }
}

/// A builder the template itself puts in force before `byte` overrides
/// the include point's; `None` when the template leaves it alone.
fn local_builder<'a>(
    tpl: &'a FileFacts,
    byte: u32,
    name: &str,
    branches: &[(u32, u32)],
    defined: &HashSet<&str>,
    from_include: &Builder<'a>,
) -> Option<Builder<'a>> {
    let mut last: Option<(u32, Builder<'a>)> = None;
    for e in &tpl.template_overrides {
        if e.name != name || e.byte >= byte {
            continue;
        }
        let active = active_arm(e.arm, branches);
        if active == Some(false) {
            continue;
        }
        let b = if e.identity {
            if !defined.contains(name) && matches!(from_include, Builder::Identity) {
                Builder::Identity
            } else {
                continue;
            }
        } else if active.is_none() {
            Builder::Ambiguous
        } else {
            match &e.pasted {
                Some(p) => Builder::Paste(p),
                None => Builder::Ambiguous,
            }
        };
        if last.is_none_or(|(at, _)| e.byte > at) {
            last = Some((e.byte, b));
        }
    }
    last.map(|(_, b)| b)
}

pub(super) fn is_ident(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with(|c: char| c.is_ascii_digit())
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Whether any enclosing arm is definitely off. An unknown arm may be
/// on, so it does not suppress.
fn gates_off(
    gates: &[TemplateGate],
    defined: &HashSet<&str>,
    undefined: &HashSet<&str>,
) -> bool {
    gates
        .iter()
        .any(|g| gate(g, defined, undefined) == Some(false))
}

/// Every arm provably on. Used for template definitions, where an unknown
/// `#if CONFIG` may leave the definition out.
fn gates_on(
    gates: &[TemplateGate],
    defined: &HashSet<&str>,
    undefined: &HashSet<&str>,
) -> bool {
    gates
        .iter()
        .all(|g| gate(g, defined, undefined) == Some(true))
}

fn gate(
    g: &TemplateGate,
    defined: &HashSet<&str>,
    undefined: &HashSet<&str>,
) -> Option<bool> {
    let v = match (g.expr, g.name.as_str()) {
        (true, "0") => Some(false),
        (true, "1") => Some(true),
        (true, _) => None, // `#if FOO` tests the value, not just definedness.
        (_, n) if defined.contains(n) => Some(true),
        (_, n) if undefined.contains(n) => Some(false),
        _ => None,
    };
    v.map(|v| v != g.negated)
}

fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use cgg_core::{FileFacts, ids::FileId};
    use tree_sitter::Parser;

    use super::*;
    use crate::LanguagePlugin;

    fn facts(path: &str, src: &str, id: u64) -> FileFacts {
        let mut p = Parser::new();
        p.set_language(&tree_sitter_c::LANGUAGE.into()).unwrap();
        let tree = p.parse(src, None).unwrap();
        let path = PathBuf::from(path);
        let mut f = super::super::c::CPlugin.extract(
            &crate::ExtractCtx::plain(),
            FileId::new_u64(id),
            &path,
            &tree,
            src.as_bytes(),
        );
        f.path = path;
        f
    }

    fn run(files: &[FileFacts]) -> (Graph, TemplateMaterialization) {
        let mut graph = Graph::default();
        let mut next = 1000u64;
        let mut ids: HashMap<(String, String), CallableId> = HashMap::new();
        let out = materialize(&mut graph, files, |_l, identity, name, _| {
            *ids.entry((identity.to_string(), name.to_string()))
                .or_insert_with(|| {
                    next += 1;
                    CallableId::new_u64(next)
                })
        });
        (graph, out)
    }

    const TPL: &str = "#ifdef XML_TOK_IMPL_C\n\
        #  ifndef PREFIX\n\
        #    define PREFIX(ident) ident\n\
        #  endif\n\
        int PREFIX(alpha)(void) { return PREFIX(beta)(); }\n\
        int PREFIX(beta)(void) { return 0; }\n\
        #endif\n";

    fn names(graph: &Graph) -> Vec<String> {
        let mut v: Vec<String> = graph
            .callables
            .values()
            .map(|c| c.simple_name.clone())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn two_prefixes_in_one_tu_keep_distinct_instances() {
        let tpl = facts("/r/tpl.c", TPL, 1);
        let inc = facts(
            "/r/a.c",
            "#define XML_TOK_IMPL_C\n\
             #define PREFIX(i) n_##i\n\
             #include \"tpl.c\"\n\
             #undef XML_TOK_IMPL_C\n\
             #undef PREFIX\n\
             #define XML_TOK_IMPL_C\n\
             #define PREFIX(i) w_##i\n\
             #include \"tpl.c\"\n",
            2,
        );
        let (graph, out) = run(&[tpl, inc]);
        assert_eq!(names(&graph), ["n_alpha", "n_beta", "w_alpha", "w_beta"]);
        // One same-instance call each, never n_alpha -> w_beta.
        assert_eq!(out.edges, 2);
        assert_eq!(
            out.lookup.get(FileId::new_u64(2), "n_alpha"),
            Some(
                *graph
                    .callables
                    .iter()
                    .find(|(_, c)| c.simple_name == "n_alpha")
                    .unwrap()
                    .0
            )
        );
    }

    #[test]
    fn the_same_prefix_in_another_tu_is_a_distinct_id() {
        let tpl = facts("/r/tpl.c", TPL, 1);
        let a = facts(
            "/r/a.c",
            "#define XML_TOK_IMPL_C\n#define PREFIX(i) n_##i\n#include \"tpl.c\"\n",
            2,
        );
        let b = facts(
            "/r/b.c",
            "#define XML_TOK_IMPL_C\n#define PREFIX(i) n_##i\n#include \"tpl.c\"\n",
            3,
        );
        let (graph, _) = run(&[tpl, a, b]);
        let alpha: Vec<_> = graph
            .callables
            .values()
            .filter(|c| c.simple_name == "n_alpha")
            .map(|c| c.id)
            .collect();
        assert_eq!(alpha.len(), 2);
        assert_ne!(alpha[0], alpha[1]);
    }

    #[test]
    fn repeated_indistinguishable_include_collapses_to_one_node() {
        let tpl = facts("/r/tpl.c", TPL, 1);
        let inc = facts(
            "/r/a.c",
            "#define XML_TOK_IMPL_C\n#define PREFIX(i) n_##i\n\
             #include \"tpl.c\"\n#include \"tpl.c\"\n",
            2,
        );
        let (graph, out) = run(&[tpl, inc]);
        assert_eq!(names(&graph), ["n_alpha", "n_beta"]);
        // The duplicate instance's call site is the same byte, so its
        // edge collapses too.
        assert_eq!(out.edges, 1);
        assert_eq!(out.lookup.len(), 2);
    }

    #[test]
    fn the_template_identity_default_applies_without_a_builder() {
        let tpl = facts("/r/tpl.c", TPL, 1);
        let inc = facts("/r/a.c", "#define XML_TOK_IMPL_C\n#include \"tpl.c\"\n", 2);
        let (graph, _) = run(&[tpl, inc]);
        assert_eq!(names(&graph), ["alpha", "beta"]);
    }

    #[test]
    fn no_variant_without_the_enable_witness() {
        let tpl = facts("/r/tpl.c", TPL, 1);
        let inc = facts("/r/a.c", "#define PREFIX(i) n_##i\n#include \"tpl.c\"\n", 2);
        let (graph, out) = run(&[tpl, inc]);
        assert!(graph.callables.is_empty(), "{:?}", names(&graph));
        assert_eq!(out.skipped, 2);
    }

    #[test]
    fn a_definition_in_an_unrelated_arm_is_not_an_enable_witness() {
        let tpl = facts("/r/tpl.c", TPL, 1);
        let inc = facts(
            "/r/a.c",
            "#define PREFIX(i) n_##i\n#if 0\n#define XML_TOK_IMPL_C\n#endif\n#include \"tpl.c\"\n",
            2,
        );
        let (graph, _) = run(&[tpl, inc]);
        assert!(graph.callables.is_empty());
    }

    #[test]
    fn a_standalone_template_file_mints_nothing() {
        let tpl = facts("/r/tpl.c", TPL, 1);
        let (graph, _) = run(&[tpl]);
        assert!(graph.callables.is_empty());
    }

    #[test]
    fn an_inactive_include_mints_nothing() {
        let tpl = facts("/r/tpl.c", TPL, 1);
        let inc = facts(
            "/r/a.c",
            "#define XML_TOK_IMPL_C\n#define PREFIX(i) n_##i\n\
             #if 0\n#include \"tpl.c\"\n#endif\n",
            2,
        );
        let (graph, _) = run(&[tpl, inc]);
        assert!(graph.callables.is_empty());
    }

    #[test]
    fn an_undef_stops_the_builder_and_falls_back() {
        let tpl = facts("/r/tpl.c", TPL, 1);
        let inc = facts(
            "/r/a.c",
            "#define XML_TOK_IMPL_C\n#define PREFIX(i) n_##i\n#undef PREFIX\n\
             #include \"tpl.c\"\n",
            2,
        );
        let (graph, _) = run(&[tpl, inc]);
        assert_eq!(names(&graph), ["alpha", "beta"]);
    }

    #[test]
    fn a_non_paste_builder_is_ambiguous_and_does_not_fall_back() {
        let tpl = facts("/r/tpl.c", TPL, 1);
        let inc = facts(
            "/r/a.c",
            "#define XML_TOK_IMPL_C\n#define PREFIX(i) fn(i)\n#include \"tpl.c\"\n",
            2,
        );
        let (graph, _) = run(&[tpl, inc]);
        assert!(graph.callables.is_empty());
    }

    #[test]
    fn declarations_expose_the_builder_and_enclosing_arm() {
        let f = facts("/r/tpl.c", TPL, 1);
        let d = f.definitions.iter().find(|d| d.template.is_some()).unwrap();
        let info = d.template.as_ref().unwrap();
        assert_eq!(
            (info.builder.as_str(), info.ident.as_str()),
            ("PREFIX", "alpha")
        );
        assert!(info.gates.iter().any(|g| g.name == "XML_TOK_IMPL_C"));
        assert!(f.template_fallbacks.iter().any(|n| n == "PREFIX"));
        assert_eq!(f.template_calls.len(), 1);
        assert_eq!(f.template_calls[0].ident, "beta");
    }

    #[test]
    fn a_builder_change_after_a_declaration_does_not_point_at_the_old_name() {
        let tpl = facts(
            "/r/tpl.c",
            "#ifdef XML_TOK_IMPL_C\n#ifndef PREFIX\n#define PREFIX(i) i\n#endif\n\
             int PREFIX(leaf)(void) { return 0; }\n\
             int PREFIX(early)(void) { return PREFIX(leaf)(); }\n\
             #undef PREFIX\n#define PREFIX(i) w_##i\n\
             int PREFIX(leaf2)(void) { return 0; }\n\
             int PREFIX(after)(void) { return PREFIX(leaf)(); }\n#endif\n",
            1,
        );
        let inc = facts(
            "/r/a.c",
            "#define XML_TOK_IMPL_C\n#define PREFIX(i) n_##i\n#include \"tpl.c\"\n",
            2,
        );
        let (graph, out) = run(&[tpl, inc]);
        assert_eq!(names(&graph), ["n_early", "n_leaf", "w_after", "w_leaf2"]);
        // Only the call written while `n_` was in force reaches n_leaf;
        // the later one expands to w_leaf, which no definition names.
        assert_eq!(out.edges, 1);
        let edge = &graph.edges[0];
        assert_eq!(graph.callables[&edge.src].simple_name, "n_early");
        assert_eq!(graph.callables[&edge.dst].simple_name, "n_leaf");
        assert!(
            graph
                .edges
                .iter()
                .all(|e| graph.callables[&e.src].simple_name != "w_after")
        );
    }

    #[test]
    fn a_call_under_if_zero_is_not_an_edge() {
        let tpl = facts(
            "/r/tpl.c",
            "#ifdef XML_TOK_IMPL_C\n#ifndef PREFIX\n#define PREFIX(i) i\n#endif\n\
             int PREFIX(alpha)(void) {\n#if 0\n  return PREFIX(beta)();\n#else\n\
               return 0;\n#endif\n}\nint PREFIX(beta)(void) { return 0; }\n#endif\n",
            1,
        );
        let inc = facts(
            "/r/a.c",
            "#define XML_TOK_IMPL_C\n#define PREFIX(i) n_##i\n#include \"tpl.c\"\n",
            2,
        );
        let (graph, out) = run(&[tpl, inc]);
        assert_eq!(names(&graph), ["n_alpha", "n_beta"]);
        assert_eq!(out.edges, 0);
    }

    #[test]
    fn a_builder_in_a_sibling_arm_does_not_apply() {
        let tpl = facts("/r/tpl.c", TPL, 1);
        let inc = facts(
            "/r/a.c",
            "#ifdef A\n#define XML_TOK_IMPL_C\n\n#define PREFIX(i) a_##i\n\
             #else\n#define XML_TOK_IMPL_C\n#include \"tpl.c\"\n#endif\n",
            2,
        );
        let (graph, _) = run(&[tpl, inc]);
        assert_eq!(names(&graph), ["alpha", "beta"]);
    }

    #[test]
    fn a_template_local_undef_before_a_definition_blocks_it() {
        let tpl = facts(
            "/r/tpl.c",
            "#ifdef XML_TOK_IMPL_C\n#ifndef PREFIX\n#define PREFIX(i) i\n#endif\n\
             #undef PREFIX\nint PREFIX(alpha)(void) { return 0; }\n#endif\n",
            1,
        );
        let inc = facts(
            "/r/a.c",
            "#define XML_TOK_IMPL_C\n#define PREFIX(i) n_##i\n#include \"tpl.c\"\n",
            2,
        );
        let (graph, _) = run(&[tpl, inc]);
        assert!(graph.callables.is_empty(), "{:?}", names(&graph));
    }

    #[test]
    fn an_else_arm_of_a_dead_if_is_active() {
        let tpl = facts("/r/tpl.c", TPL, 1);
        let inc = facts(
            "/r/a.c",
            "#define XML_TOK_IMPL_C\n#define PREFIX(i) n_##i\n\
             #if 0\n#include \"other.c\"\n#else\n#include \"tpl.c\"\n#endif\n",
            2,
        );
        let (graph, _) = run(&[tpl, inc]);
        assert_eq!(names(&graph), ["n_alpha", "n_beta"]);
    }

    #[test]
    fn a_call_targets_only_a_definition_in_its_own_arm() {
        let tpl = facts(
            "/r/tpl.c",
            "#ifdef XML\n#ifndef PREFIX\n#define PREFIX(i) i\n#endif\n\
             int PREFIX(t)(int x) { return x; }\n\
             int PREFIX(a)(void) { return PREFIX(t)(1); }\n\
             #else\nint PREFIX(t)(void) { return 0; }\n\
             int PREFIX(b)(void) { return PREFIX(t)(); }\n#endif\n",
            1,
        );
        for (define, owner, line) in
            [("#define XML\n", "n_a", 5), ("#undef XML\n", "n_b", 8)]
        {
            let inc = facts(
                "/r/a.c",
                &format!(
                    "{define}#define XML_TOK_IMPL_C\n#define PREFIX(i) n_##i\n#include \"tpl.c\"\n"
                ),
                2,
            );
            let (graph, out) = run(&[tpl.clone(), inc]);
            assert_eq!(out.edges, 1, "{define}");
            let e = &graph.edges[0];
            assert_eq!(graph.callables[&e.src].simple_name, owner);
            assert_eq!(graph.callables[&e.dst].start_line, line);
        }
    }

    #[test]
    fn a_call_convention_line_above_the_name_still_declares_a_template() {
        let tpl = facts(
            "/r/tpl.c",
            "#ifndef PREFIX\n#define PREFIX(i) i\n#endif\n\
             static int CALLING\nPREFIX(alpha)(void) { return PREFIX(beta)(); }\n\
             static int CALLING\nPREFIX(beta)(void) { return 0; }\n\
             int PREFIX(plain)(void) { return 0; }\n",
            1,
        );
        assert_eq!(
            tpl.definitions
                .iter()
                .filter(|d| d.template.is_some())
                .count(),
            3
        );
        let inc = facts("/r/a.c", "#define PREFIX(i) n_##i\n#include \"tpl.c\"\n", 2);
        let (graph, out) = run(&[tpl, inc]);
        assert_eq!(names(&graph), ["n_alpha", "n_beta", "n_plain"]);
        assert_eq!(out.edges, 1);
        let e = &graph.edges[0];
        assert_eq!(graph.callables[&e.src].simple_name, "n_alpha");
        assert_eq!(graph.callables[&e.src].start_line, 4);
        assert_eq!(graph.callables[&e.dst].simple_name, "n_beta");
        assert_eq!(graph.callables[&e.dst].start_line, 6);
    }
}
