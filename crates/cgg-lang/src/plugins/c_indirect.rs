//! C field-store facts for the opt-in indirect-call pass.
//!
//! A call through a struct field (`parser->m_processor(…)`) runs whatever
//! the code assigned to that field (`parser->m_processor =
//! contentProcessor`). Nothing here resolves a pair; this walk records the
//! two halves — declared aggregate/member identity, store sites with a bare
//! function name, and call sites through `x.f` / `p->f` — and the resolver
//! (`cgg_resolve::indirect_c`) joins them across a file's own `#include`
//! chain.
//!
//! The walk runs only when the run asked for the pass
//! (`ExtractCtx::indirect_calls`); an ordinary run pays nothing.
//!
//! Scope is bounded on purpose:
//!
//! * A receiver must be a bare identifier with a declared aggregate type
//!   (a parameter, local or file variable). Field-of-field receivers
//!   (`a.b->f`) and arbitrary pointer flow stay out.
//! * A store's right-hand side must be a bare name (`f`, `&f`). Locals
//!   shadowing that name are recorded, not followed.
//! * Only C's direct field syntax is read. A macro invocation's typed
//!   arguments are kept on the side; the macro pass (`c_macro`) turns a
//!   matching formal-to-member call in the resolved body into a site.

use std::collections::HashSet;

use cgg_core::indirect_c::{
    CAggregate, CFieldSite, CFieldStore, CIndirectFacts, CMacroActual, CMacroCall,
    CMember, CTypeBase, CTypeRef, CTypedef,
};
use tree_sitter::{Node, Tree};

/// A name bound over `start_byte..end_byte` together with its declared
/// type. Parameters and locals share the table; scope filtering is by
/// span.
#[derive(Clone)]
struct Binding {
    name: String,
    ty: CTypeRef,
    start_byte: u32,
    end_byte: u32,
}

struct Walk<'s> {
    src: &'s [u8],
    out: CIndirectFacts,
    bindings: Vec<Binding>,
    /// End bytes of the compound statements (and for bodies) currently
    /// open, innermost last. `u32::MAX` at file scope.
    scopes: Vec<u32>,
    /// Specifier node ids already recorded, so a typedef's anonymous
    /// target is not recorded twice.
    recorded: HashSet<usize>,
}

/// Every field-store fact of one file, in source order.
pub(super) fn collect(tree: &Tree, src: &[u8]) -> CIndirectFacts {
    let mut w = Walk {
        src,
        out: CIndirectFacts::default(),
        bindings: Vec::new(),
        scopes: vec![u32::MAX],
        recorded: HashSet::new(),
    };
    w.visit(tree.root_node());
    let mut out = w.out;
    out.aggregates.shrink_to_fit();
    out.typedefs.shrink_to_fit();
    out.sites.shrink_to_fit();
    out.macro_calls.shrink_to_fit();
    out.stores.shrink_to_fit();
    out
}

impl Walk<'_> {
    fn text(&self, n: Node) -> &str {
        n.utf8_text(self.src).unwrap_or("")
    }

    fn visit(&mut self, node: Node) {
        match node.kind() {
            "function_definition" => {
                self.parameters(node);
                let end = node.end_byte() as u32;
                self.scopes.push(end);
                if let Some(body) = node.child_by_field_name("body") {
                    self.visit(body);
                }
                self.scopes.pop();
                return;
            }
            "type_definition" => {
                self.record_typedef(node);
                self.walk_children(node);
                return;
            }
            "struct_specifier" | "union_specifier" => {
                if self.recorded.insert(node.id()) {
                    self.record_aggregate(node, false);
                }
                self.walk_children(node);
                return;
            }
            "compound_statement" | "for_statement" | "if_statement"
            | "switch_statement" | "while_statement" => {
                self.scopes.push(node.end_byte() as u32);
                self.walk_children(node);
                self.scopes.pop();
                return;
            }
            "declaration" | "condition_declaration" => {
                self.record_declaration(node);
                self.walk_children(node);
                return;
            }
            "assignment_expression" => {
                self.record_store(node);
                self.walk_children(node);
                return;
            }
            "call_expression" => {
                self.record_call(node);
                self.record_macro_actuals(node);
                self.walk_children(node);
                return;
            }
            _ => {}
        }
        self.walk_children(node);
    }

    fn walk_children(&mut self, node: Node) {
        let mut c = node.walk();
        if c.goto_first_child() {
            loop {
                self.visit(c.node());
                if !c.goto_next_sibling() {
                    break;
                }
            }
        }
    }

    /// The parameters of a function definition, in scope over its body.
    fn parameters(&mut self, def: Node) {
        let Some(decl) = def.child_by_field_name("declarator") else {
            return;
        };
        let Some(params) = find_parameters(decl) else {
            return;
        };
        let end = def.end_byte() as u32;
        let mut c = params.walk();
        for p in params.named_children(&mut c) {
            if p.kind() != "parameter_declaration" {
                continue;
            }
            self.bind(p, end);
        }
    }

    /// A local variable declaration; a function pointer local is a
    /// variable and binds, a prototype does not.
    fn record_declaration(&mut self, decl: Node) {
        let Some(end) = self.scopes.last().copied() else {
            return;
        };
        let mut c = decl.walk();
        for d in decl.children_by_field_name("declarator", &mut c) {
            self.bind_in(d, decl, end);
        }
    }

    fn bind(&mut self, decl: Node, end: u32) {
        let Some(d) = decl.child_by_field_name("declarator") else {
            return;
        };
        self.bind_in(d, decl, end);
    }

    fn bind_in(&mut self, declarator: Node, decl: Node, end: u32) {
        let Some(name_node) = declared_name(declarator) else {
            return;
        };
        let name = self.text(name_node).to_string();
        if name.is_empty() {
            return;
        }
        let Some(ty) = self.type_of(decl, declarator) else {
            return;
        };
        if ty.base == CTypeBase::Other {
            // A non-aggregate local still shadows any outer binding of
            // its name, so keep it with its uninteresting type.
        }
        let start = name_node.start_byte() as u32;
        let end = end.max(start + 1);
        self.bindings.push(Binding {
            name,
            ty,
            start_byte: start,
            end_byte: end,
        });
    }

    /// The type `decl`'s `declarator` declares: the declaration's type
    /// specifier plus every pointer the declarator writes.
    fn type_of(&mut self, decl: Node, declarator: Node) -> Option<CTypeRef> {
        let ty = decl.child_by_field_name("type")?;
        let base = match ty.kind() {
            "struct_specifier" => self.tag_base(ty, false),
            "union_specifier" => self.tag_base(ty, true),
            "type_identifier" | "identifier" => {
                CTypeBase::Alias(self.text(ty).to_string())
            }
            _ => CTypeBase::Other,
        };
        Some(CTypeRef {
            base,
            stars: pointer_depth(declarator).min(u8::MAX as u32) as u8,
        })
    }

    fn tag_base(&mut self, spec: Node, union: bool) -> CTypeBase {
        if let Some(name) = spec.child_by_field_name("name") {
            CTypeBase::Tag {
                union,
                name: self.text(name).to_string(),
            }
        } else {
            // An anonymous struct is only meaningful through the typedef
            // that names it; record it if the typedef has not yet.
            if spec.child_by_field_name("body").is_some()
                && self.recorded.insert(spec.id())
            {
                self.record_aggregate(spec, true);
            }
            CTypeBase::Anon(spec.start_byte() as u32)
        }
    }

    fn record_typedef(&mut self, node: Node) {
        let Some(ty) = node.child_by_field_name("type") else {
            return;
        };
        let base = match ty.kind() {
            "struct_specifier" => self.tag_base(ty, false),
            "union_specifier" => self.tag_base(ty, true),
            "type_identifier" | "identifier" => {
                CTypeBase::Alias(self.text(ty).to_string())
            }
            _ => CTypeBase::Other,
        };
        let mut c = node.walk();
        for d in node.children_by_field_name("declarator", &mut c) {
            let Some(name_node) = typedef_name(d) else {
                continue;
            };
            let name = self.text(name_node);
            if name.is_empty() {
                continue;
            }
            self.out.typedefs.push(CTypedef {
                name: name.to_string(),
                target: CTypeRef {
                    base: base.clone(),
                    stars: pointer_depth(d).min(u8::MAX as u32) as u8,
                },
                callable: contains_kind(d, "function_declarator"),
                decl_byte: d.start_byte() as u32,
            });
        }
        // An anonymous target's members live under this typedef's name.
        if let CTypeBase::Anon(byte) = base
            && let Some(idx) = self.out.anon.get(&byte).copied()
            && let Some(name) =
                typedef_name(node.child_by_field_name("declarator").unwrap_or(node))
        {
            let alias = self.text(name).to_string();
            if let Some(a) = self.out.aggregates.get_mut(idx) {
                a.alias = alias;
            }
        }
    }

    fn record_aggregate(&mut self, spec: Node, anonymous: bool) {
        let tag = if anonymous {
            String::new()
        } else {
            spec.child_by_field_name("name")
                .map(|n| self.text(n).to_string())
                .unwrap_or_default()
        };
        let union = spec.kind() == "union_specifier";
        let idx = self.out.aggregates.len();
        self.out.aggregates.push(CAggregate {
            union,
            tag,
            alias: String::new(),
            decl_byte: spec.start_byte() as u32,
            members: Vec::new(),
        });
        if spec.child_by_field_name("name").is_none() {
            self.out.anon.insert(spec.start_byte() as u32, idx);
        }
        let Some(body) = spec.child_by_field_name("body") else {
            return;
        };
        let mut c = body.walk();
        for field in body.named_children(&mut c) {
            if field.kind() != "field_declaration" {
                continue;
            }
            self.record_member(field, idx);
            // Nested anonymous/other specifiers in the member's type.
            if let Some(ty) = field.child_by_field_name("type") {
                self.visit(ty);
            }
        }
    }

    fn record_member(&mut self, field: Node, idx: usize) {
        let Some(ty) = field.child_by_field_name("type") else {
            return;
        };
        let base = match ty.kind() {
            "struct_specifier" => self.tag_base(ty, false),
            "union_specifier" => self.tag_base(ty, true),
            "type_identifier" | "identifier" => {
                CTypeBase::Alias(self.text(ty).to_string())
            }
            _ => CTypeBase::Other,
        };
        let mut c = field.walk();
        for d in field.children_by_field_name("declarator", &mut c) {
            let Some(name_node) = declared_name(d) else {
                continue;
            };
            let name = self.text(name_node);
            if name.is_empty() {
                continue;
            }
            let member = CMember {
                name: name.to_string(),
                ty: CTypeRef {
                    base: base.clone(),
                    stars: pointer_depth(d).min(u8::MAX as u32) as u8,
                },
                function_pointer: declared_function_pointer(d),
                decl_byte: d.start_byte() as u32,
            };
            if let Some(a) = self.out.aggregates.get_mut(idx) {
                a.members.push(member);
            }
        }
    }

    fn record_store(&mut self, node: Node) {
        let Some(op) = node.child_by_field_name("operator") else {
            return;
        };
        if self.text(op) != "=" {
            return;
        }
        let Some(left) = node.child_by_field_name("left") else {
            return;
        };
        let (field, recv, arrow) = match field_target(left, self.src) {
            Some(v) => v,
            None => return,
        };
        let Some(right) = node.child_by_field_name("right") else {
            return;
        };
        let Some(value_node) = stored_name(right) else {
            return;
        };
        let value = self.text(value_node).to_string();
        let site_byte = node.start_byte() as u32;
        let Some(binding) = self.binding_at(&recv.name, site_byte) else {
            return;
        };
        // Only a local (or parameter) makes the bare name a value at the
        // store. A file-scope `static Processor f;` is a declaration of
        // the function itself, not a shadow.
        let shadowed = self
            .binding_at(&value, site_byte)
            .is_some_and(|b| b.end_byte != u32::MAX);
        self.out.stores.push(CFieldStore {
            field: field.name,
            recv: binding.ty,
            arrow,
            value,
            site_byte,
            site_line: (node.start_position().row as u32) + 1,
            shadowed,
        });
    }

    fn record_call(&mut self, node: Node) {
        let Some(func) = node.child_by_field_name("function") else {
            return;
        };
        let func = unwrap_parens(func);
        let Some((field, recv, arrow)) = field_target(func, self.src) else {
            return;
        };
        let site_byte = node.start_byte() as u32;
        let Some(binding) = self.binding_at(&recv.name, site_byte) else {
            return;
        };
        self.out.sites.push(CFieldSite {
            field: field.name,
            recv: binding.ty,
            arrow,
            macro_name: None,
            projection: None,
            address_of: false,
            site_byte,
            site_line: (node.start_position().row as u32) + 1,
        });
    }

    /// The typed arguments of a call written `NAME(…)`: a macro body may
    /// use one as a receiver. Which formal it is only the resolved macro
    /// knows, so every eligible position is kept. Ordinary calls whose
    /// name is no macro simply never match.
    fn record_macro_actuals(&mut self, node: Node) {
        let Some(func) = node.child_by_field_name("function") else {
            return;
        };
        if func.kind() != "identifier" {
            return;
        }
        let Some(args) = node.child_by_field_name("arguments") else {
            return;
        };
        let macro_name = self.text(func);
        if macro_name.is_empty() {
            return;
        }
        let mut actuals = Vec::new();
        let mut position = 0u32;
        let mut c = args.walk();
        for arg in args.named_children(&mut c) {
            if arg.kind() == "comment" {
                continue;
            }
            let at = position;
            position += 1;
            let Some((root, projection, address_of)) = actual_receiver(arg, self.src)
            else {
                continue;
            };
            let Some(binding) = self.binding_at(&root.name, root.byte) else {
                continue;
            };
            // An uninteresting base cannot name an aggregate; a
            // projection does not change the root's kind.
            if binding.ty.base == CTypeBase::Other {
                continue;
            }
            actuals.push(CMacroActual {
                position: at,
                recv: binding.ty,
                projection,
                address_of,
            });
        }
        if !actuals.is_empty() {
            let macro_name = macro_name.to_string();
            self.out.macro_calls.push(CMacroCall {
                macro_name,
                site_byte: node.start_byte() as u32,
                site_line: (node.start_position().row as u32) + 1,
                actuals,
            });
        }
    }

    /// The innermost typed binding of `name` in scope at `byte`; `None`
    /// when there is none or two declarations tie with different types.
    fn binding_at(&self, name: &str, byte: u32) -> Option<Binding> {
        let mut best: Option<&Binding> = None;
        for b in &self.bindings {
            if b.name != name || b.start_byte > byte || byte >= b.end_byte {
                continue;
            }
            match best {
                None => best = Some(b),
                Some(cur) if b.start_byte > cur.start_byte => best = Some(b),
                Some(cur) if b.start_byte == cur.start_byte && b.ty == cur.ty => {}
                Some(_) => return None,
            }
        }
        best.cloned()
    }
}

/// The receiver and field of a `p->f` / `p.f` expression, with whether it
/// was written with `->`. Only a bare identifier receiver is admitted.
fn field_target(node: Node, src: &[u8]) -> Option<(RecvField, RecvIdent, bool)> {
    if node.kind() != "field_expression" {
        return None;
    }
    let arg = node.child_by_field_name("argument")?;
    if arg.kind() != "identifier" {
        return None;
    }
    let field = node.child_by_field_name("field")?;
    let arrow = node
        .child_by_field_name("operator")
        .map(|op| op.utf8_text(src).unwrap_or("") == "->")
        .unwrap_or(false);
    Some((
        RecvField {
            name: field.utf8_text(src).unwrap_or("").to_string(),
        },
        RecvIdent {
            name: arg.utf8_text(src).unwrap_or("").to_string(),
        },
        arrow,
    ))
}

struct RecvField {
    name: String,
}
struct RecvIdent {
    name: String,
}

struct ActualRoot {
    name: String,
    byte: u32,
}

/// An invocation argument that can become a receiver: a bare identifier
/// or one field projection on one, optionally `&`-taken and parenthesised.
/// Anything computed (calls, casts, indexing) is not admitted.
fn actual_receiver(
    node: Node,
    src: &[u8],
) -> Option<(ActualRoot, Option<(String, bool)>, bool)> {
    let mut n = unwrap_parens(node);
    let mut address_of = false;
    if n.kind() == "pointer_expression" {
        let op = n.child_by_field_name("operator")?;
        if op.utf8_text(src).ok()? != "&" {
            return None;
        }
        address_of = true;
        n = unwrap_parens(n.child_by_field_name("argument")?);
    }
    let root = |n: Node| {
        Some(ActualRoot {
            name: n.utf8_text(src).ok()?.to_string(),
            byte: n.start_byte() as u32,
        })
    };
    match n.kind() {
        "identifier" => Some((root(n)?, None, address_of)),
        "field_expression" => {
            let arg = unwrap_parens(n.child_by_field_name("argument")?);
            if arg.kind() != "identifier" {
                return None;
            }
            let field = n.child_by_field_name("field")?;
            let name = field.utf8_text(src).ok()?.to_string();
            let arrow = match n.child_by_field_name("operator")?.utf8_text(src).ok()? {
                "->" => true,
                "." => false,
                _ => return None,
            };
            Some((root(arg)?, Some((name, arrow)), address_of))
        }
        _ => None,
    }
}

/// A declarator of a function returning a pointer is not a function
/// pointer, so only a pointer written around the name itself counts.
fn declared_function_pointer(mut n: Node) -> bool {
    for _ in 0..16 {
        match n.kind() {
            "function_declarator" => {
                let Some(d) = n.child_by_field_name("declarator") else {
                    return false;
                };
                return pointer_around_name(d);
            }
            "pointer_declarator"
            | "array_declarator"
            | "attributed_declarator"
            | "init_declarator"
            | "parenthesized_declarator" => {
                n = match n
                    .child_by_field_name("declarator")
                    .or_else(|| n.named_children(&mut n.walk()).last())
                {
                    Some(d) => d,
                    None => return false,
                };
            }
            _ => return false,
        }
    }
    false
}

fn pointer_around_name(mut d: Node) -> bool {
    for _ in 0..8 {
        match d.kind() {
            "pointer_declarator" => return true,
            "parenthesized_declarator" | "attributed_declarator" => {
                d = match d
                    .child_by_field_name("declarator")
                    .or_else(|| d.named_children(&mut d.walk()).last())
                {
                    Some(x) => x,
                    None => return false,
                };
            }
            _ => return false,
        }
    }
    false
}

/// The bare name on a store's right-hand side: `f` or `&f`.
fn stored_name(node: Node<'_>) -> Option<Node<'_>> {
    let node = unwrap_parens(node);
    match node.kind() {
        "identifier" => Some(node),
        "pointer_expression" => {
            let mut cursor = node.walk();
            if !node.children(&mut cursor).any(|child| child.kind() == "&") {
                return None;
            }
            let argument = unwrap_parens(node.child_by_field_name("argument")?);
            (argument.kind() == "identifier").then_some(argument)
        }
        _ => None,
    }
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

/// The identifier a declarator declares, through pointer, array, paren
/// and attribute layers. A function pointer local declares its name; a
/// function prototype (`int f(void)`) declares none here.
fn declared_name(mut n: Node) -> Option<Node> {
    for _ in 0..16 {
        match n.kind() {
            "identifier" | "field_identifier" => return Some(n),
            "pointer_declarator"
            | "array_declarator"
            | "attributed_declarator"
            | "parenthesized_declarator"
            | "init_declarator" => {
                n = n
                    .child_by_field_name("declarator")
                    .or_else(|| n.named_children(&mut n.walk()).last())?;
            }
            "function_declarator" => {
                n = n
                    .child_by_field_name("declarator")
                    .filter(|d| d.kind() == "parenthesized_declarator")?;
            }
            _ => return None,
        }
    }
    None
}

/// The name a `typedef` declarator gives its type, through the same
/// layers, function types included.
fn typedef_name(mut n: Node) -> Option<Node> {
    for _ in 0..16 {
        match n.kind() {
            "identifier" | "type_identifier" => return Some(n),
            "pointer_declarator"
            | "array_declarator"
            | "attributed_declarator"
            | "parenthesized_declarator"
            | "function_declarator" => {
                n = n
                    .child_by_field_name("declarator")
                    .or_else(|| n.named_children(&mut n.walk()).last())?;
            }
            _ => return None,
        }
    }
    None
}

/// How many `*`s a declarator writes around its name.
fn pointer_depth(mut n: Node) -> u32 {
    let mut count = 0;
    for _ in 0..16 {
        match n.kind() {
            "pointer_declarator" => {
                count += 1;
                n = match n.child_by_field_name("declarator") {
                    Some(d) => d,
                    None => break,
                };
            }
            "parenthesized_declarator"
            | "attributed_declarator"
            | "function_declarator"
            | "init_declarator"
            | "array_declarator" => {
                n = match n
                    .child_by_field_name("declarator")
                    .or_else(|| n.named_children(&mut n.walk()).last())
                {
                    Some(d) => d,
                    None => break,
                };
            }
            _ => break,
        }
    }
    count
}

fn contains_kind(n: Node, kind: &str) -> bool {
    if n.kind() == kind {
        return true;
    }
    let mut c = n.walk();
    for child in n.named_children(&mut c) {
        if contains_kind(child, kind) {
            return true;
        }
    }
    false
}

/// The parameter list of a function declarator.
fn find_parameters(mut n: Node) -> Option<Node> {
    for _ in 0..16 {
        match n.kind() {
            "function_declarator" => return n.child_by_field_name("parameters"),
            "pointer_declarator"
            | "parenthesized_declarator"
            | "attributed_declarator" => {
                n = n
                    .child_by_field_name("declarator")
                    .or_else(|| n.named_children(&mut n.walk()).last())?;
            }
            _ => return None,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect_src(text: &str) -> CIndirectFacts {
        let mut p = tree_sitter::Parser::new();
        p.set_language(&tree_sitter_c::LANGUAGE.into()).unwrap();
        let tree = p.parse(text, None).unwrap();
        collect(&tree, text.as_bytes())
    }

    #[test]
    fn function_pointer_members_are_only_direct_pointer_declarators() {
        let facts = collect_src(
            "struct s { int(PTRCALL *handler)(struct s *state); void *p; void (*g)(int); int *f(void); };\n",
        );
        let agg = &facts.aggregates[0];
        assert!(agg.member("handler").unwrap().function_pointer);
        assert!(agg.member("g").unwrap().function_pointer);
        assert!(!agg.member("p").unwrap().function_pointer);
        // A function returning a pointer is not represented as a member.
        assert!(agg.member("f").is_none());
        assert_eq!(agg.member("handler").unwrap().ty.stars, 1);
    }

    #[test]
    fn invocation_actuals_keep_root_type_projection_and_address() {
        let facts = collect_src(
            "void f(struct s *p, struct s v) {\n A(&p->m); B(v); C((&(p->m))); D(p->m, v.m); E(p->m()); F((struct s *)p); G(p[0]); H(q);\n}\n",
        );
        let got: Vec<_> = facts
            .macro_calls
            .iter()
            .flat_map(|call| {
                call.actuals.iter().map(|a| {
                    assert!(matches!(a.recv.base, CTypeBase::Tag { .. }));
                    (
                        call.macro_name.as_str(),
                        a.position,
                        a.address_of,
                        a.projection.clone(),
                    )
                })
            })
            .collect();
        assert_eq!(
            got,
            [
                ("A", 0, true, Some(("m".into(), true))),
                ("B", 0, false, None),
                ("C", 0, true, Some(("m".into(), true))),
                ("D", 0, false, Some(("m".into(), true))),
                ("D", 1, false, Some(("m".into(), false))),
            ]
        );
        assert_eq!(facts.macro_calls[0].actuals[0].recv.stars, 1);
        assert_eq!(facts.macro_calls[1].actuals[0].recv.stars, 0);
    }

    #[test]
    fn an_object_pointer_root_is_not_an_actual() {
        let facts = collect_src("void f(int *p) { X(p); }\n");
        assert!(facts.macro_calls.is_empty());
    }
}
