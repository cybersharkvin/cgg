//! Calls spelled in C macro replacement lists. These belong to the
//! invocation's C scope, not the file (often a header) that spells them.

use std::collections::HashMap;
use std::path::Path;

use cgg_core::{
    FileFacts, FnMacro, RefRecord, facts::CMacroDirective, indirect_c::CFieldSite,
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
        return Some(CMacroDirective::Object {
            name: name.into(),
            byte,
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
pub(super) fn linkage_wrapper(n: Node, src: &[u8]) -> bool {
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
pub(super) fn include_guard(node: Node, src: &[u8]) -> bool {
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
enum Binding {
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

struct Index<'a> {
    names: HashMap<&'a str, Vec<Definition>>,
    includes: Vec<Vec<Include>>,
    macros: &'a [Vec<FnMacro>],
}

struct Search {
    path: [usize; INCLUDE_DEPTH as usize + 1],
    budget: usize,
    missing_header: bool,
}

impl Index<'_> {
    /// An exact quoted include can contribute one definition. Do not pick
    /// one of several active candidates or resolve through a guessed path.
    fn lookup(&self, file: usize, byte: u32, name: &str) -> Option<Binding> {
        let defs = self.names.get(name)?;
        let mut search = Search {
            path: [usize::MAX; INCLUDE_DEPTH as usize + 1],
            budget: 128,
            missing_header: false,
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

pub(super) fn expand(files: &mut [&mut FileFacts], macros: &[Vec<FnMacro>], sites: bool) {
    let directives: Vec<_> = files
        .iter_mut()
        .map(|f| std::mem::take(&mut f.c_macro_directives))
        .collect();
    if !files
        .iter()
        .zip(macros)
        .any(|(f, ms)| f.language == "c" && ms.iter().any(|m| m.body.contains('(')))
    {
        return;
    }
    let mut names: HashMap<&str, Vec<Definition>> = HashMap::new();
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
            });
        }
        for d in &directives[file] {
            let (name, byte, binding) = match d {
                CMacroDirective::Object { name, byte } => (name, *byte, Binding::Blocked),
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
    };
    let mut cache = HashMap::new();
    // Reuse the worklist across invocations. It doubles as the visited
    // set: a repeated macro body adds no new terminal names at this byte.
    let mut work = Vec::new();
    let mut field_cache = HashMap::new();
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_c::LANGUAGE.into())
        .expect("bundled C grammar");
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
            let target = field_cache.entry(id).or_insert_with(|| {
                let extract =
                    |(f, i): MacroId, p: &mut Parser| field_template(&macros[f][i], p);
                let (target, mut transparent) = extract(id, &mut parser)?;
                let mut cursor = id;
                while let Some(&prev) = previous.get(&cursor) {
                    let (other, other_transparent) = extract(prev, &mut parser)?;
                    if other != target {
                        return None;
                    }
                    transparent &= other_transparent;
                    cursor = prev;
                }
                Some((target, transparent))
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
                macro_name: Some(call.macro_name.clone()),
                projection: actual.projection.clone(),
                address_of: actual.address_of,
                local_store,
                site_byte: call.site_byte,
                site_line: call.site_line,
            });
        }
    }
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

#[derive(PartialEq, Eq)]
struct FieldTemplate {
    position: u32,
    field: String,
    arrow: bool,
    parenthesized: bool,
}

/// One callback slot per invocation. Multiple distinct slots at the
/// same byte cannot be independently anchored and capped. The flag is
/// true only when the whole replacement list is this call with no
/// arguments of its own, so the bound argument is evaluated exactly
/// here and nothing can run between a preceding store and the call.
fn field_template(m: &FnMacro, parser: &mut Parser) -> Option<(FieldTemplate, bool)> {
    if !m.body.contains(['.', '>']) {
        return None;
    }
    let (tree, text) = body_tree(m, parser)?;
    let body = body_node(&tree)?;
    let locals = crate::locals::collect("c", &tree, text.as_bytes());
    let mut out: Option<(FieldTemplate, bool)> = None;
    let mut pending = vec![body];
    while let Some(n) = pending.pop() {
        if skipped(n) {
            continue;
        }
        if n.kind() == "call_expression" {
            if let Some(target) = field_call(n, m, &text, &locals) {
                if out.as_ref().is_some_and(|(other, _)| *other != target) {
                    return None;
                }
                let transparent =
                    sole_call(body, n) && out.as_ref().is_none_or(|(_, t)| *t);
                out = Some((target, transparent));
            }
            // An outer macro may discard its arguments without evaluation.
            continue;
        }
        let mut cursor = n.walk();
        pending.extend(n.named_children(&mut cursor));
    }
    out
}

fn field_call(
    call: Node,
    m: &FnMacro,
    text: &str,
    locals: &[cgg_core::LocalBinding],
) -> Option<FieldTemplate> {
    let f = unwrap_parens(call.child_by_field_name("function")?);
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
    Some(FieldTemplate {
        position: position as u32,
        field: field.into(),
        arrow,
        parenthesized: receiver != arg,
    })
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
    if m.body.len() > MAX_EXPANSION_BYTES || !m.body.contains('(') {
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
    use cgg_core::indirect_c::{CFieldStore, CMacroActual, CMacroCall};

    fn macro_with(body: &str) -> FnMacro {
        FnMacro {
            name: "M".into(),
            params: vec!["state".into(), "other".into()],
            body: body.into(),
            ..Default::default()
        }
    }

    fn fields(body: &str) -> Vec<(u32, String, bool)> {
        let mut p = Parser::new();
        p.set_language(&tree_sitter_c::LANGUAGE.into()).unwrap();
        field_template(&macro_with(body), &mut p)
            .into_iter()
            .map(|(t, _)| (t.position, t.field, t.arrow))
            .collect()
    }

    fn transparent(body: &str) -> bool {
        let mut p = Parser::new();
        p.set_language(&tree_sitter_c::LANGUAGE.into()).unwrap();
        field_template(&macro_with(body), &mut p).is_some_and(|(_, t)| t)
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
                site_byte: site,
                site_line: 1,
                actuals: vec![CMacroActual {
                    position: 0,
                    ..Default::default()
                }],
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
                site_byte: 100,
                site_line: 1,
                actuals: vec![CMacroActual {
                    position: 0,
                    address_of,
                    local_store: Some(byte),
                    ..Default::default()
                }],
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
            site_byte: 100,
            site_line: 1,
            actuals: vec![CMacroActual {
                position: 0,
                address_of: true,
                local_store: Some(50),
                ..Default::default()
            }],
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
}
