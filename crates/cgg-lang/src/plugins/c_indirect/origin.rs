//! Receiver-origin facts for projected field calls.
//!
//! A call written `p->f->handler()` runs a callback the field `f` points
//! at. When the only thing ever stored into `f` is the result of an
//! accessor (`p->f = get_encoding()`), and that accessor's body is exactly
//! `return &object.member;`, `f` can only point into the accessor's object.
//! The table pass can then read that object's slots instead of every
//! table of the type.
//!
//! Both halves keep their literal token-paste builder (`NS(name)`,
//! `ns(object)`); [`record_include_origin`] records the prefix/suffix each
//! builder has at an `#include` site, so a template included twice with
//! different builders keeps its two instantiations apart. Everything here
//! runs only when `--c-profile` supplied guards; without a profile the
//! walk records nothing here and the graph is unchanged.
//!
//! Bounded: a body with a statement other than a `return` or a local
//! declaration, a return whose arm the profile cannot decide, or an
//! accessor that is not reachable by name all leave the origin
//! `uncertain` — the resolver then keeps every candidate.

use cgg_core::indirect_c::{
    CCallStore, CFieldEscape, CFieldHazard, CGetter, CIncludeBuilder, CInitDecl,
    CTypeBase, CTypeRef, CWholeWrite,
};

use super::super::c_profile::Active;
use super::{Walk, field_and_index, unwrap_parens};

impl Walk<'_> {
    /// Record a write to a projected field: `p->f = accessor()` is an
    /// origin, every other write makes the origin inexact.
    pub(super) fn record_call_store(&mut self, node: tree_sitter::Node) {
        let Some(guards) = self.guards.as_ref() else {
            return;
        };
        let active = guards.active_at(node);
        if active == Active::No {
            return;
        }
        let Some(op) = node.child_by_field_name("operator") else {
            return;
        };
        let Some(left) = node.child_by_field_name("left") else {
            return;
        };
        let site_byte = node.start_byte() as u32;
        let Some((field, recv, arrow, array, _index)) = field_and_index(left, self.src)
        else {
            // `(*p).f`, `p[i].f` and through an unknown call.
            self.record_hazard(left, site_byte);
            return;
        };
        if array {
            return;
        }
        let Some(binding) = self.binding_at(&recv.name, site_byte) else {
            return;
        };
        if binding.ty.base == CTypeBase::Other {
            return;
        }
        let callee = (self.text(op) == "=")
            .then(|| node.child_by_field_name("right"))
            .flatten()
            .map(|r| unwrap_parens(r))
            .and_then(|r| accessor_call(r, self.src))
            // A local of the callee's name shadows the file-scope
            // accessor; a file-scope prototype does not.
            .filter(|c| {
                !self
                    .binding_at(c, site_byte)
                    .is_some_and(|b| b.end_byte != u32::MAX)
            })
            // An active object-like alias names the real accessor.
            .and_then(|c| self.alias_target(&c, site_byte));
        self.out.call_stores.push(CCallStore {
            field: field.name,
            recv: binding.ty,
            arrow,
            callee,
            site_byte,
            uncertain: active != Active::Yes,
        });
    }

    /// The trailing field a (possibly subscripted or dereferenced) place
    /// names, whatever its root expression is.
    fn field_any(&self, node: tree_sitter::Node) -> Option<String> {
        let mut n = unwrap_parens(node);
        for _ in 0..16 {
            match n.kind() {
                "subscript_expression" => {
                    n = unwrap_parens(n.child_by_field_name("argument")?)
                }
                "field_expression" => {
                    let field = n.child_by_field_name("field")?;
                    return Some(self.text(field).to_string());
                }
                "pointer_expression" => {
                    n = unwrap_parens(n.child_by_field_name("argument")?)
                }
                _ => return None,
            }
        }
        None
    }

    /// The declared type a receiver expression denotes when it is known:
    /// a bound name, optionally dereferenced or indexed.
    fn recv_type(&self, node: tree_sitter::Node, byte: u32) -> Option<CTypeRef> {
        let mut stars_down = 0u32;
        let mut n = unwrap_parens(node);
        for _ in 0..16 {
            match n.kind() {
                "pointer_expression"
                    if n.child_by_field_name("operator")
                        .is_some_and(|o| self.text(o) == "*") =>
                {
                    stars_down += 1;
                    n = unwrap_parens(n.child_by_field_name("argument")?)
                }
                "subscript_expression" => {
                    stars_down += 1;
                    n = unwrap_parens(n.child_by_field_name("argument")?)
                }
                "identifier" => {
                    let binding = self.binding_at(self.text(n), byte)?;
                    if binding.ty.base == CTypeBase::Other {
                        return None;
                    }
                    let mut ty = binding.ty.clone();
                    ty.stars = ty.stars.saturating_sub(stars_down as u8);
                    return Some(ty);
                }
                _ => return None,
            }
        }
        None
    }

    /// A write, escape or update through a non-bare field receiver.
    pub(super) fn record_hazard(&mut self, place: tree_sitter::Node, byte: u32) {
        let Some(guards) = self.guards.as_ref() else {
            return;
        };
        if guards.active_at(place) == Active::No {
            return;
        }
        let Some(field) = self.field_any(place) else {
            return;
        };
        // Only a *field* place, not a bare name or a pure subscript.
        let mut n = unwrap_parens(place);
        while n.kind() == "subscript_expression" {
            let Some(inner) = n.child_by_field_name("argument") else {
                return;
            };
            n = unwrap_parens(inner);
        }
        if n.kind() != "field_expression" {
            return;
        }
        let recv = n
            .child_by_field_name("argument")
            .and_then(|arg| self.recv_type(arg, byte));
        self.out.hazards.push(CFieldHazard { field, recv });
    }

    /// A whole-object write: the object every field belongs to changes.
    pub(super) fn record_whole_write(&mut self, place: tree_sitter::Node, byte: u32) {
        let Some(guards) = self.guards.as_ref() else {
            return;
        };
        if guards.active_at(place) == Active::No {
            return;
        }
        let Some(ty) = self.recv_type(place, byte) else {
            return;
        };
        if ty.base != CTypeBase::Other && ty.stars == 0 {
            self.out.whole_writes.push(CWholeWrite { recv: ty });
        }
    }

    /// A block-scope brace initializer or a compound literal: its
    /// designated/positional fields are writes like any other.
    pub(super) fn record_local_initializer(
        &mut self,
        val: tree_sitter::Node,
        ty: CTypeRef,
    ) {
        if self.guards.is_none() {
            return;
        }
        let val = unwrap_parens(val);
        if val.kind() != "initializer_list" || ty.base == CTypeBase::Other {
            return;
        }
        self.out.initializers.push(CInitDecl {
            name: String::new(),
            local: true,
            recv: ty,
            dims: Vec::new(),
            site_byte: val.start_byte() as u32,
            items: super::init_items(val, self.src),
        });
    }

    /// The identifier `name` finally aliases at `byte`, or `None` when an
    /// active `#undef`/opaque definition stops the chain.
    ///
    /// A directive in an arm the profile cannot decide leaves two possible
    /// replacements, so the whole alias abstains instead of silently taking
    /// the nearest one.
    pub(super) fn alias_target(&self, name: &str, byte: u32) -> Option<String> {
        let mut cur = name.to_string();
        for _ in 0..8 {
            let mut found = None;
            for alias in self.aliases.iter().rev() {
                if alias.byte >= byte || alias.name != cur {
                    continue;
                }
                match self.activity.get(&alias.byte) {
                    Some(Active::No) => continue,
                    Some(Active::Unknown) => return None,
                    _ => {
                        found = Some(alias);
                        break;
                    }
                }
            }
            let Some(alias) = found else {
                return Some(cur);
            };
            if alias.undef || alias.param.is_some() {
                return None;
            }
            // Only a replacement that *is* one identifier renames the
            // designator; `f()` or `g x` are not followed.
            let token = alias.body.as_deref()?.trim();
            if token.is_empty()
                || !token
                    .bytes()
                    .all(|b| b == b'_' || b.is_ascii_alphanumeric())
                || token.as_bytes()[0].is_ascii_digit()
            {
                return None;
            }
            cur = token.to_string();
        }
        None
    }

    /// Record one object-like `#define`/`#undef` for alias expansion.
    ///
    /// `#undef` shares the `preproc_call` node with `#pragma` and friends,
    /// so its directive token decides. Any other `preproc_call` is not an
    /// alias event.
    pub(super) fn record_alias(&mut self, node: tree_sitter::Node) {
        let undef = if node.kind() == "preproc_call" {
            let undef = node
                .child_by_field_name("directive")
                .is_some_and(|d| self.text(d).trim() == "#undef");
            if !undef { false } else { true }
        } else {
            false
        };
        let name = if undef {
            let rest = node
                .child_by_field_name("argument")
                .map(|a| self.text(a))
                .unwrap_or("");
            match rest.split_whitespace().next() {
                Some(n) => n.to_string(),
                None => return,
            }
        } else {
            match node.child_by_field_name("name") {
                Some(n) => self.text(n).to_string(),
                None => return,
            }
        };
        if name.is_empty() {
            return;
        }
        let function = node.kind() == "preproc_function_def";
        let body = (!undef).then(|| {
            node.child_by_field_name("value")
                .map(|v| self.text(v).to_string())
                .unwrap_or_default()
        });
        let param = function.then(|| {
            node.child_by_field_name("parameters")
                .map(|p| self.text(p))
                .unwrap_or("")
                .trim()
                .trim_start_matches('(')
                .trim_end_matches(')')
                .trim()
                .to_string()
        });
        self.aliases.push(super::Alias {
            name,
            byte: node.start_byte() as u32,
            body,
            param,
            undef,
        });
    }

    /// Record `&p->f`: an alias may write the field from here on.
    pub(super) fn record_escape(&mut self, node: tree_sitter::Node) {
        let Some(guards) = self.guards.as_ref() else {
            return;
        };
        if guards.active_at(node) == Active::No {
            return;
        }
        let Some(op) = node.child_by_field_name("operator") else {
            return;
        };
        if self.text(op) != "&" {
            return;
        }
        let Some(arg) = node.child_by_field_name("argument") else {
            return;
        };
        let arg = unwrap_parens(arg);
        let byte = node.start_byte() as u32;
        let Some((field, recv, arrow, array, _index)) = field_and_index(arg, self.src)
        else {
            self.record_hazard(arg, byte);
            return;
        };
        if array {
            return;
        }
        let Some(binding) = self.binding_at(&recv.name, byte) else {
            return;
        };
        if binding.ty.base == CTypeBase::Other {
            return;
        }
        self.out.escapes.push(CFieldEscape {
            field: field.name,
            recv: binding.ty,
            arrow,
        });
    }

    /// Record a definition whose body is `return &object.member;`.
    pub(super) fn record_getter(&mut self, def: tree_sitter::Node) {
        let Some(guards) = self.guards.as_ref() else {
            return;
        };
        let outer = guards.active_at(def);
        if outer == Active::No {
            return;
        }
        let Some((name, name_builder)) = builder_name(def, self.src) else {
            return;
        };
        let Some(body) = def.child_by_field_name("body") else {
            return;
        };
        if body.kind() != "compound_statement" {
            return;
        }
        let mut returns = Vec::new();
        if !statements(body, &mut returns) {
            return;
        }
        if returns.is_empty() {
            return;
        }
        // One entry per possibly-compiled return: its configuration and
        // origin. Only the arms *inside* the body are decided here; the
        // definition's own outer arms are the include site's business
        // (`outer_certain`). Using the parse-based guard chain, not a
        // per-gate replay, keeps file redefinitions unknown too.
        let mut seen = Vec::with_capacity(returns.len());
        for r in returns {
            let active = guards.active_between(r, def);
            if active == Active::No {
                seen.push((false, false, None));
                continue;
            }
            let origin = return_origin(r, self.src);
            let certain = active == Active::Yes && origin.is_some();
            seen.push((true, certain, origin));
        }
        if !seen.iter().any(|(possible, _, _)| *possible) {
            return;
        }
        let file_local = is_file_local(def, self.src);
        let any_uncertain_other = |this: usize| {
            seen.iter()
                .enumerate()
                .any(|(i, (possible, certain, _))| i != this && *possible && !*certain)
        };
        for (i, (possible, certain, origin)) in seen.iter().enumerate() {
            if !*possible {
                continue;
            }
            let Some((object, object_builder, member)) = origin else {
                continue;
            };
            self.out.getters.push(CGetter {
                name: name.clone(),
                name_builder: name_builder.clone(),
                object: object.clone(),
                object_builder: object_builder.clone(),
                member: member.clone(),
                site_byte: def.start_byte() as u32,
                // Configuration gates are resolved at the include site,
                // where the translation unit's own defines are known.
                uncertain: !*certain || any_uncertain_other(i),
                outer_certain: outer == Active::Yes,
                file_local,
                gates: super::super::c::template_gates(def, self.src),
            });
        }
    }

    /// The paste builders in effect at a quoted `#include`, and whether
    /// the include itself provably compiles.
    pub(super) fn record_include_origin(&mut self, node: tree_sitter::Node) {
        let Some(guards) = self.guards.as_ref() else {
            return;
        };
        let active = guards.active_at(node);
        if active == Active::No {
            return;
        }
        let site_byte = node.start_byte() as u32;
        self.out
            .include_active
            .insert(site_byte, active == Active::Yes);
        // The last possible definition before the site of each builder
        // name is the one the preprocessor uses. A directive the profile
        // cannot decide may or may not be the last one, so it still
        // replaces (or clears) the builder; a provably inactive one does
        // not count at all.
        // Slot: name, byte, builder, "unproven". An override in an arm the
        // profile cannot decide may or may not be the one in effect, so its
        // builder is unproven even when its replacement reads cleanly.
        let mut last: Vec<(String, u32, Option<(String, String)>, bool)> = Vec::new();
        let mut state: Vec<(String, bool)> = Vec::new();
        for event in self.overrides {
            if event.byte >= site_byte {
                continue;
            }
            let active = self
                .activity
                .get(&event.byte)
                .copied()
                .unwrap_or(Active::Yes);
            if active == Active::No {
                continue;
            }
            let certain = active == Active::Yes;
            let name = event.name.clone();
            let defined = !event.undef;
            match state.iter_mut().find(|(n, _)| *n == name) {
                Some(slot) => slot.1 = defined,
                None => state.push((name.clone(), defined)),
            }
            if event.undef {
                if certain {
                    // Definite: the builder is out of effect entirely.
                    last.retain(|(n, _, _, _)| *n != name);
                } else {
                    // Undecided: both "earlier builder" and "none" remain.
                    match last.iter_mut().find(|(n, _, _, _)| *n == name) {
                        Some(slot) => {
                            slot.2 = None;
                            slot.3 = true;
                        }
                        None => last.push((name, event.byte, None, true)),
                    }
                }
                continue;
            }
            let builder = if !certain {
                None
            } else {
                match &event.pasted {
                    Some(p) => Some((p.prefix.clone(), p.suffix.clone())),
                    None if event.identity => Some((String::new(), String::new())),
                    // A one-parameter macro whose body is exactly the
                    // parameter is an identity builder wherever it is
                    // written, not only under a self-default `#ifndef`.
                    None => self
                        .aliases
                        .iter()
                        .find(|a| a.byte == event.byte)
                        .filter(|a| {
                            a.param.is_some() && a.body.as_deref() == a.param.as_deref()
                        })
                        .map(|_| (String::new(), String::new())),
                }
            };
            let unproven = !certain || builder.is_none();
            match last.iter_mut().find(|(n, _, _, _)| *n == name) {
                Some(slot) => {
                    slot.1 = event.byte;
                    slot.2 = builder;
                    slot.3 |= unproven;
                }
                None => last.push((name, event.byte, builder, unproven)),
            }
        }
        // Every object-like directive, including the empty-bodied ones
        // the shared override facts skip.
        for alias in &self.aliases {
            if alias.byte >= site_byte
                || self.activity.get(&alias.byte) == Some(&Active::No)
            {
                continue;
            }
            let defined = !alias.undef;
            match state.iter_mut().find(|(n, _)| *n == alias.name) {
                Some(slot) => slot.1 = defined,
                None => state.push((alias.name.clone(), defined)),
            }
        }
        let mut defined = Vec::new();
        let mut undefined = Vec::new();
        for (name, d) in state {
            if d {
                defined.push(name);
            } else {
                undefined.push(name);
            }
        }
        self.out.include_defined.insert(site_byte, defined);
        self.out.include_undefined.insert(site_byte, undefined);
        for (name, _, builder, unproven) in last {
            self.out.include_builders.push(CIncludeBuilder {
                site_byte,
                name,
                prefix: builder.as_ref().map(|b| b.0.clone()).unwrap_or_default(),
                suffix: builder.as_ref().map(|b| b.1.clone()).unwrap_or_default(),
                unknown: unproven || builder.is_none(),
            });
        }
    }
}

/// Gather the body's `return` statements, descending configuration arms.
/// A local declaration is ignored; any other statement makes the body
/// inexact.
fn statements<'a>(
    node: tree_sitter::Node<'a>,
    out: &mut Vec<tree_sitter::Node<'a>>,
) -> bool {
    let skip = [
        node.child_by_field_name("condition"),
        node.child_by_field_name("name"),
    ];
    let mut c = node.walk();
    for child in node.named_children(&mut c) {
        if skip.iter().flatten().any(|n| n.id() == child.id()) {
            continue;
        }
        match child.kind() {
            "comment"
            | "declaration"
            | "preproc_def"
            | "preproc_function_def"
            | "preproc_include"
            | "preproc_call" => {}
            "return_statement" => out.push(child),
            "preproc_if" | "preproc_ifdef" | "preproc_elif" | "preproc_elifdef"
            | "preproc_else" => {
                if !statements(child, out) {
                    return false;
                }
            }
            // Any other statement may change the object or the returned
            // value; the origin is no longer exact.
            _ => return false,
        }
    }
    true
}

/// The bare callee of a call expression.
fn accessor_call(node: tree_sitter::Node, src: &[u8]) -> Option<String> {
    if node.kind() != "call_expression" {
        return None;
    }
    let func = node.child_by_field_name("function")?;
    if func.kind() != "identifier" {
        return None;
    }
    Some(func.utf8_text(src).ok()?.to_string())
}

/// The definition's identifier, and `Some(builder)` when the declarator
/// spells it as `BUILDER(ident)`. Return types and parameters nest the
/// declarator, so walk to the identifier and read the function layer that
/// wraps it.
fn builder_name(def: tree_sitter::Node, src: &[u8]) -> Option<(String, Option<String>)> {
    let name = name_node(def.child_by_field_name("declarator")?)?;
    if name.kind() != "identifier" {
        return None;
    }
    let name_text = name.utf8_text(src).ok()?.to_string();
    let Some(fd) = name.parent().filter(|fd| {
        fd.kind() == "function_declarator"
            && fd.child_by_field_name("declarator").map(|d| d.id()) == Some(name.id())
    }) else {
        return Some((name_text, None));
    };
    // `BUILDER(ident)(…)`: the function layer around the identifier holds
    // the pasted identifier as its single bare parameter.
    let params = fd.child_by_field_name("parameters")?;
    let mut c = params.walk();
    let kids: Vec<_> = params
        .named_children(&mut c)
        .filter(|p| p.kind() != "comment")
        .collect();
    let [p] = kids.as_slice() else {
        return Some((name_text, None));
    };
    if p.kind() != "parameter_declaration"
        || p.child_by_field_name("declarator").is_some()
    {
        return Some((name_text, None));
    }
    let Some(ty) = p
        .child_by_field_name("type")
        .filter(|t| t.kind() == "type_identifier")
    else {
        return Some((name_text, None));
    };
    Some((ty.utf8_text(src).ok()?.to_string(), Some(name_text)))
}

/// The declarator's own identifier, through every wrapping layer.
fn name_node(mut n: tree_sitter::Node) -> Option<tree_sitter::Node> {
    for _ in 0..16 {
        match n.kind() {
            "identifier" => return Some(n),
            "pointer_declarator"
            | "function_declarator"
            | "attributed_declarator"
            | "parenthesized_declarator"
            | "array_declarator" => {
                n = n
                    .child_by_field_name("declarator")
                    .or_else(|| n.named_children(&mut n.walk()).last())?;
            }
            _ => return None,
        }
    }
    None
}

/// `&object.member`, with the object a bare name or `BUILDER(name)`.
fn return_origin(
    ret: tree_sitter::Node,
    src: &[u8],
) -> Option<(String, Option<String>, String)> {
    let expr = unwrap_parens(ret.named_child(0)?);
    if expr.kind() != "pointer_expression" {
        return None;
    }
    let op = expr.child_by_field_name("operator")?;
    if op.utf8_text(src).ok()? != "&" {
        return None;
    }
    let fe = unwrap_parens(expr.child_by_field_name("argument")?);
    if fe.kind() != "field_expression" {
        return None;
    }
    let arrow = fe.child_by_field_name("operator")?;
    if arrow.utf8_text(src).ok()? != "." {
        return None;
    }
    let member = fe.child_by_field_name("field")?;
    if member.kind() != "field_identifier" {
        return None;
    }
    let member = member.utf8_text(src).ok()?.to_string();
    let obj = unwrap_parens(fe.child_by_field_name("argument")?);
    match obj.kind() {
        "identifier" => Some((obj.utf8_text(src).ok()?.to_string(), None, member)),
        "call_expression" => {
            let func = obj.child_by_field_name("function")?;
            if func.kind() != "identifier" {
                return None;
            }
            let args = obj.child_by_field_name("arguments")?;
            let mut c = args.walk();
            let named: Vec<_> = args
                .named_children(&mut c)
                .filter(|n| n.kind() != "comment")
                .collect();
            let [arg] = named.as_slice() else {
                return None;
            };
            if arg.kind() != "identifier" {
                return None;
            }
            Some((
                arg.utf8_text(src).ok()?.to_string(),
                Some(func.utf8_text(src).ok()?.to_string()),
                member,
            ))
        }
        _ => None,
    }
}

/// The definition declares `static` storage, so it is file-local.
fn is_file_local(def: tree_sitter::Node, src: &[u8]) -> bool {
    let mut c = def.walk();
    def.children(&mut c).any(|n| {
        n.kind() == "storage_class_specifier"
            && n.utf8_text(src).is_ok_and(|t| t.trim() == "static")
    })
}
