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
//!
//! The same walk records the callback half: a call written through a
//! function parameter (`cb(…)`, `(*cb)(…)`, where the formal is a
//! function pointer, a function type or a typedef) and the bare functions
//! passed at a supplying call's argument position (`walk(&c, visitor)`).
//! A site is dropped when a local shadows the formal, when the formal was
//! reassigned or address-escaped before it, when a same-file macro of the
//! name intercepts the call, or when the call need not run (a macro
//! argument, an unevaluated operand). An argument is dropped when it is
//! not bare, is locally shadowed, or may have been rewritten by a macro.

use std::collections::{HashMap, HashSet};

use cgg_core::facts::TemplateOverride;

use super::c_profile::Active;
use cgg_core::indirect_c::{
    CAggregate, CCallbackArg, CCallbackSite, CFieldSite, CFieldStore, CIndirectFacts,
    CInitDecl, CInitIndex, CInitItem, CMacroActual, CMacroCall, CMember, CTypeBase,
    CTypeRef, CTypedef,
};
use tree_sitter::{Node, Tree};

mod origin;

/// A name bound over `start_byte..end_byte` together with its declared
/// type. Parameters and locals share the table; scope filtering is by
/// span.
#[derive(Clone)]
struct Binding {
    name: String,
    ty: CTypeRef,
    start_byte: u32,
    end_byte: u32,
    /// Set on a function parameter: its zero-based position. A call whose
    /// callee resolves to one of these calls through the parameter.
    param_index: Option<u32>,
    /// The declared type is a function or a callable typedef, so a call
    /// through it is valid C.
    callable: bool,
}

/// One candidate callback call of the function being walked, held until
/// the whole body is seen: a reassignment or address escape after it may
/// still disqualify a later site but never an earlier one.
struct PendingSite {
    name: String,
    position: u32,
    /// The parameter binding's start byte, matched against taint events.
    param_start: u32,
    site_byte: u32,
    site_line: u32,
    args: Vec<CCallbackArg>,
}

/// The function currently being walked. Callback facts are attributed to
/// its definition byte (the resolver's index), and taints are kept by
/// parameter binding, not by name, so a shadowed local cannot taint.
struct FnCtx {
    owner_byte: u32,
    end_byte: u32,
    pending: Vec<PendingSite>,
    /// `(parameter binding start, taint byte)`.
    taints: Vec<(u32, u32)>,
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
    /// Innermost last; empty at file scope.
    fns: Vec<FnCtx>,
    /// Earliest object-like `#define` per name, earliest function-like one,
    /// and earliest include, all by byte. A substitution can rename the
    /// local, field or stored function, so a witness whose names could fall
    /// under one bails. Lookups are by name, so a failed witness costs no
    /// file scan.
    object_defines: HashMap<String, u32>,
    function_defines: HashMap<String, u32>,
    earliest_include: Option<u32>,
    /// `--c-profile` guard evaluation; `None` keeps the unconditional walk.
    guards: Option<super::c_profile::Guards<'s>>,
    /// The file's macro directives so far, for the builder in effect at an
    /// include site.
    overrides: &'s [TemplateOverride],
    /// Profile decision for each macro directive, by start byte.
    activity: HashMap<u32, Active>,
    /// Object-like aliases (`#define A B`) with `None` for `#undef`, in
    /// source order. A call designator can be one, so it is expanded
    /// before the accessor is looked up.
    aliases: Vec<Alias>,
}

/// One object-like or function-like macro directive, for alias and
/// builder replay. `undef` is an `#undef`; `param` is the single
/// parameter of a function-like macro.
#[derive(Clone)]
struct Alias {
    name: String,
    byte: u32,
    body: Option<String>,
    param: Option<String>,
    undef: bool,
}

/// Every field-store fact of one file, in source order.
pub(super) fn collect<'s>(
    tree: &Tree,
    src: &'s [u8],
    guards: Option<super::c_profile::Guards<'s>>,
    overrides: &'s [TemplateOverride],
) -> CIndirectFacts {
    let mut w = Walk {
        src,
        guards,
        overrides,
        activity: HashMap::new(),
        aliases: Vec::new(),
        out: CIndirectFacts::default(),
        bindings: Vec::new(),
        scopes: vec![u32::MAX],
        recorded: HashSet::new(),
        fns: Vec::new(),
        object_defines: HashMap::new(),
        function_defines: HashMap::new(),
        earliest_include: None,
    };
    w.visit(tree.root_node());
    let mut out = w.out;
    out.aggregates.shrink_to_fit();
    out.typedefs.shrink_to_fit();
    out.sites.shrink_to_fit();
    out.macro_calls.shrink_to_fit();
    out.stores.shrink_to_fit();
    if out.callback_sites.len() > 1 {
        out.callback_sites
            .sort_by_key(|s| (s.site_byte, s.position));
    }
    if out.callback_args.len() > 1 {
        out.callback_args.sort_by_key(|a| (a.site_byte, a.position));
    }
    out
}

impl Walk<'_> {
    /// Record one preprocessing directive in source order. The walk visits
    /// directives as it meets them, so only directives already passed can
    /// affect a later witness; a directive between the three statements is
    /// still caught as an interposed sibling.
    fn record_directive(&mut self, node: Node) {
        match node.kind() {
            "preproc_include" => {
                let at = node.start_byte() as u32;
                self.earliest_include =
                    Some(self.earliest_include.map_or(at, |b| b.min(at)));
            }
            "preproc_def" | "preproc_function_def" => {
                let name = node
                    .child_by_field_name("name")
                    .map(|n| n.utf8_text(self.src).unwrap_or("").to_string());
                if let Some(name) = name {
                    let at = node.start_byte() as u32;
                    let map = if node.kind() == "preproc_def" {
                        &mut self.object_defines
                    } else {
                        &mut self.function_defines
                    };
                    map.entry(name)
                        .and_modify(|b| *b = (*b).min(at))
                        .or_insert(at);
                }
            }
            _ => {}
        }
    }

    fn text(&self, n: Node) -> &str {
        n.utf8_text(self.src).unwrap_or("")
    }

    /// A profile proves the source at `node` is not compiled. Facts that
    /// are not dispatch sites (aggregates, stores, callback witnesses)
    /// stay unconditional; only a site here can become a false edge.
    fn inactive(&self, node: Node) -> bool {
        self.guards
            .as_ref()
            .is_some_and(|g| g.active_at(node).definitely_inactive())
    }

    fn visit(&mut self, node: Node) {
        match node.kind() {
            "function_definition" => {
                self.record_getter(node);
                self.parameters(node);
                let end = node.end_byte() as u32;
                self.scopes.push(end);
                self.fns.push(FnCtx {
                    owner_byte: super::c::definition_start(
                        node,
                        super::c::folded_header_call(node),
                    )
                    .start_byte() as u32,
                    end_byte: end,
                    pending: Vec::new(),
                    taints: Vec::new(),
                });
                if let Some(body) = node.child_by_field_name("body") {
                    self.visit(body);
                }
                self.scopes.pop();
                self.finish_function();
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
                if self.scopes.len() == 1 {
                    self.record_initializers(node);
                }
                self.walk_children(node);
                return;
            }
            "preproc_include"
            | "preproc_def"
            | "preproc_function_def"
            | "preproc_call" => {
                if let Some(g) = self.guards.as_ref() {
                    self.activity
                        .insert(node.start_byte() as u32, g.active_at(node));
                }
                if node.kind() == "preproc_include" {
                    self.record_include_origin(node);
                } else if let Some(g) = self.guards.as_ref() {
                    if g.active_at(node) != Active::No {
                        self.record_alias(node);
                    }
                }
                self.record_directive(node);
                self.walk_children(node);
                return;
            }
            "assignment_expression" => {
                self.record_store(node);
                self.record_call_store(node);
                self.walk_children(node);
                return;
            }
            "pointer_expression" => {
                self.record_escape(node);
                self.walk_children(node);
                return;
            }
            "update_expression" => {
                if let Some(arg) = node.child_by_field_name("argument") {
                    self.record_hazard(arg, node.start_byte() as u32);
                }
                self.walk_children(node);
                return;
            }
            "compound_literal_expression" => {
                self.record_compound_literal(node);
                self.walk_children(node);
                return;
            }
            "call_expression" => {
                if !self.record_callback_call(node) {
                    self.record_callback_args(node);
                }
                self.taint_macro_written_args(node);
                self.record_call(node);
                self.record_macro_actuals(node);
                self.walk_children(node);
                return;
            }
            "identifier" => {
                self.maybe_taint(node);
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
        let mut position = 0u32;
        for p in params.named_children(&mut c) {
            if p.kind() != "parameter_declaration" {
                continue;
            }
            self.bind_param(p, end, position);
            position += 1;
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
            self.bind_in(d, decl, end, None);
            self.record_declarator_write(decl, d);
        }
        self.record_misparsed_actuals(decl);
    }

    /// A local `T x = {…}` initializer, a `T x = other` copy, or a
    /// compound literal, so the origin pass sees every value source.
    fn record_declarator_write(&mut self, decl: Node, d: Node) {
        if d.kind() != "init_declarator" {
            return;
        }
        let Some(inner) = d.child_by_field_name("declarator") else {
            return;
        };
        let Some(value) = d.child_by_field_name("value") else {
            return;
        };
        let Some(ty) = self.type_of(decl, inner) else {
            return;
        };
        let value = unwrap_parens(value);
        if value.kind() == "initializer_list" {
            self.record_local_initializer(value, ty);
        } else {
            self.record_whole_write(inner, d.start_byte() as u32);
        }
    }

    /// `(struct S){.f = …}`: a brace list whose object is unnamed.
    fn record_compound_literal(&mut self, node: Node) {
        let Some(ty_node) = node.child_by_field_name("type") else {
            return;
        };
        let base = match ty_node.kind() {
            "struct_specifier" => self.tag_base(ty_node, false),
            "union_specifier" => self.tag_base(ty_node, true),
            "type_identifier" | "identifier" => {
                CTypeBase::Alias(self.text(ty_node).to_string())
            }
            _ => CTypeBase::Other,
        };
        let Some(value) = node.child_by_field_name("value") else {
            return;
        };
        self.record_local_initializer(value, CTypeRef { base, stars: 0 });
    }

    /// File-scope objects with a brace initializer. The list is kept as
    /// written (macros unexpanded); the C macro pass turns it into the
    /// aggregate slots a function was materialized into.
    fn record_initializers(&mut self, decl: Node) {
        let mut c = decl.walk();
        for d in decl.children_by_field_name("declarator", &mut c) {
            if d.kind() != "init_declarator" {
                continue;
            }
            let Some(inner) = d.child_by_field_name("declarator") else {
                continue;
            };
            if contains_kind(inner, "function_declarator") {
                continue;
            }
            let Some(value) = d.child_by_field_name("value") else {
                continue;
            };
            let value = unwrap_parens(value);
            if value.kind() != "initializer_list" {
                continue;
            }
            let Some(ty) = self.initializer_type(decl, inner) else {
                continue;
            };
            let name = declared_name(inner)
                .map(|n| self.text(n).to_string())
                .unwrap_or_default();
            self.out.initializers.push(CInitDecl {
                name,
                local: false,
                recv: ty,
                dims: array_dims(inner, self.src),
                site_byte: d.start_byte() as u32,
                items: init_items(value, self.src),
            });
        }
    }

    /// The type of an initialized object. Declarators may be preceded by
    /// storage class and qualifier specifiers (`static const struct S x`),
    /// so the type specifier is scavenged from the declaration's other
    /// children rather than read off the `type` field.
    fn initializer_type(&mut self, decl: Node, declarator: Node) -> Option<CTypeRef> {
        let base = find_type_node(decl)?;
        let base = match base.kind() {
            "struct_specifier" => self.tag_base(base, false),
            "union_specifier" => self.tag_base(base, true),
            "type_identifier" => CTypeBase::Alias(self.text(base).to_string()),
            _ => CTypeBase::Other,
        };
        Some(CTypeRef {
            base,
            stars: pointer_depth(declarator).min(u8::MAX as u32) as u8,
        })
    }

    /// A macro invocation the grammar read as a prototype
    /// (`RUN_TEST(HANDLER);`, its bare arguments are "types") still
    /// supplies them. The declaration's "parameters" are the invocation's
    /// argument positions, and each bare type name is kept as a value; a
    /// resolver that finds no function of that name simply drops it.
    fn record_misparsed_actuals(&mut self, decl: Node) {
        let Some(d) = decl.child_by_field_name("declarator") else {
            return;
        };
        if d.kind() != "function_declarator" {
            return;
        }
        let Some(name_node) = declared_name(d) else {
            return;
        };
        let name = self.text(name_node);
        if name.is_empty() || !super::c::is_macro_misparse(decl, name, self.src) {
            return;
        }
        let Some(params) = d.child_by_field_name("parameters") else {
            return;
        };
        let written = name.to_string();
        let site_byte = decl.start_byte() as u32;
        let mut position = 0u32;
        let mut stable = true;
        let mut c = params.walk();
        for p in params.named_children(&mut c) {
            if !stable {
                break;
            }
            let at = position;
            position += 1;
            let ty = p.child_by_field_name("type");
            stable = ty.is_some_and(|ty| {
                p.kind() == "parameter_declaration"
                    && p.child_by_field_name("declarator").is_none()
                    && matches!(ty.kind(), "type_identifier" | "primitive_type")
                    && token_cannot_expand(
                        self.text(ty),
                        ty.start_byte() as u32,
                        &self.object_defines,
                        self.earliest_include,
                    )
            });
            if p.kind() != "parameter_declaration"
                || p.child_by_field_name("declarator").is_some()
            {
                continue;
            }
            let Some(ty) = ty else {
                continue;
            };
            if ty.kind() != "type_identifier" {
                continue;
            }
            let byte = ty.start_byte() as u32;
            let value = self.text(ty).to_string();
            if value.is_empty() {
                continue;
            }
            let binding = self.binding_at(&value, byte);
            if let Some(b) = &binding
                && b.param_index.is_some()
                && !self.fns.is_empty()
            {
                // The macro text may assign through the formal.
                self.fns
                    .last_mut()
                    .unwrap()
                    .taints
                    .push((b.start_byte, site_byte));
            }
            if self.object_defines.get(&value).is_some_and(|b| *b < byte)
                || binding.is_some_and(|b| b.end_byte != u32::MAX)
            {
                continue;
            }
            self.out.callback_args.push(CCallbackArg {
                callee: written.clone(),
                position: at,
                value,
                site_byte,
                from_macro: false,
            });
        }
    }

    /// A parameter, including a function-typed declarator (`void cb(int)`)
    /// whose name `declared_name` only reaches through the function layer.
    fn bind_param(&mut self, decl: Node, end: u32, position: u32) {
        let Some(d) = decl.child_by_field_name("declarator") else {
            return;
        };
        let Some(name_node) = declared_name(d).or_else(|| function_type_name(d)) else {
            return;
        };
        self.push_binding(name_node, decl, d, end, Some(position));
    }

    fn bind_in(&mut self, declarator: Node, decl: Node, end: u32, param: Option<u32>) {
        let Some(name_node) = declared_name(declarator) else {
            return;
        };
        self.push_binding(name_node, decl, declarator, end, param);
    }

    fn push_binding(
        &mut self,
        name_node: Node,
        decl: Node,
        declarator: Node,
        end: u32,
        param: Option<u32>,
    ) {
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
        let callable = param.is_some() && parameter_is_callable(declarator, &ty.base);
        let start = name_node.start_byte() as u32;
        let end = end.max(start + 1);
        self.bindings.push(Binding {
            name,
            ty,
            start_byte: start,
            end_byte: end,
            param_index: param,
            callable,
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
                dims: array_dims(d, self.src),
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
            let dims = array_dims(d, self.src);
            let member = CMember {
                name: name.to_string(),
                ty: CTypeRef {
                    base: base.clone(),
                    stars: pointer_depth(d).min(u8::MAX as u32) as u8,
                },
                function_pointer: declared_function_pointer(d),
                array: !dims.is_empty(),
                dims,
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
        let byte = node.start_byte() as u32;
        let (field, recv, projection, arrow, array, index) =
            match store_target(left, self.src) {
                Some(v) => v,
                None => {
                    // `p = q`, `*p = q`: every field of the object changes.
                    self.record_whole_write(left, byte);
                    // `(*p).f = q`, `p[i].f = q`, `make()->f = q`.
                    self.record_hazard(left, byte);
                    return;
                }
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
            projection,
            arrow,
            array,
            index,
            value,
            site_byte,
            site_line: (node.start_position().row as u32) + 1,
            shadowed,
        });
    }

    fn record_call(&mut self, node: Node) {
        if self.inactive(node) {
            return;
        }
        let Some(func) = node.child_by_field_name("function") else {
            return;
        };
        let func = unwrap_parens(func);
        let Some((field, recv, arrow, array, index)) = field_and_index(func, self.src)
        else {
            return;
        };
        let site_byte = node.start_byte() as u32;
        let Some(binding) = self.binding_at(&recv.name, site_byte) else {
            return;
        };
        let local_store = self.local_store_witness(
            node,
            &recv.name,
            &binding,
            Some(&field.name),
            index,
        );
        self.out.sites.push(CFieldSite {
            field: field.name,
            recv: binding.ty,
            arrow,
            array,
            index,
            macro_name: None,
            projection: None,
            address_of: false,
            local_store,
            site_byte,
            site_line: (node.start_position().row as u32) + 1,
        });
    }

    /// A call written through a parameter of the enclosing function:
    /// `cb(…)` or `(*cb)(…)`. Kept as a candidate until the body is done,
    /// because a later reassignment or address escape disqualifies later
    /// sites. The callee must resolve to the formal itself (not a local of
    /// the same name), and no same-file macro of the name may intercept it.
    /// Returns `true` when it claimed the call, whose arguments it also
    /// kept.
    fn record_callback_call(&mut self, node: Node) -> bool {
        let Some(ctx) = self.fns.last() else {
            return false;
        };
        let Some(func) = node.child_by_field_name("function") else {
            return false;
        };
        let Some(name_node) = callback_callee(func, self.src) else {
            return false;
        };
        let name = self.text(name_node).to_string();
        let site_byte = node.start_byte() as u32;
        let Some(binding) = self.binding_at(&name, site_byte) else {
            return false;
        };
        let Some(position) = binding.param_index else {
            return false;
        };
        // A nested function's own parameters are not this body's, even
        // when reached through an outer binding.
        if !binding.callable || binding.end_byte != ctx.end_byte {
            return false;
        }
        if self.macro_could_intercept(&name, site_byte) || !self.evaluated_call(node) {
            return false;
        }
        let site_line = (node.start_position().row as u32) + 1;
        let mut args = Vec::new();
        {
            let Self {
                src,
                object_defines,
                earliest_include,
                bindings,
                ..
            } = self;
            push_callback_values(
                node,
                src,
                object_defines,
                *earliest_include,
                bindings,
                &mut args,
            );
        }
        self.fns.last_mut().unwrap().pending.push(PendingSite {
            name,
            position,
            param_start: binding.start_byte,
            site_byte,
            site_line,
            args,
        });
        true
    }

    /// The bare function designators of every other call's argument list —
    /// the values its callee may hand to one of its parameters. The
    /// supplying call must be proven to run.
    fn record_callback_args(&mut self, node: Node) {
        if !self.evaluated_call(node) {
            return;
        }
        let Self {
            src,
            object_defines,
            earliest_include,
            bindings,
            out,
            ..
        } = self;
        push_callback_values(
            node,
            src,
            object_defines,
            *earliest_include,
            bindings,
            &mut out.callback_args,
        );
    }

    /// A same-file `#define` of the callee name shadows the parameter
    /// before the parser sees it. Includes are not consulted: a short
    /// formal name is rarely defined by a header, and bailing on every
    /// include would leave nothing.
    fn macro_could_intercept(&self, name: &str, site_byte: u32) -> bool {
        self.object_defines
            .get(name)
            .is_some_and(|b| *b < site_byte)
            || self
                .function_defines
                .get(name)
                .is_some_and(|b| *b < site_byte)
    }

    /// The call's value is evaluated: it reaches a statement, return,
    /// assignment or initialiser through value contexts only. A call in an
    /// argument list is rejected when the enclosing callee may be a macro
    /// invocation (whether the argument is used, or used once, is its
    /// choice), and any unevaluated operand (`sizeof`) is rejected.
    fn evaluated_call(&self, call: Node) -> bool {
        let mut n = call;
        for _ in 0..64 {
            let Some(p) = n.parent() else {
                return true;
            };
            match p.kind() {
                "parenthesized_expression" => {
                    if sole_code_child(p).map(|c| c.id()) != Some(n.id()) {
                        return false;
                    }
                    n = p;
                }
                "expression_statement" | "return_statement" => {
                    return sole_code_child(p).map(|c| c.id()) == Some(n.id());
                }
                "assignment_expression" => {
                    if p.child_by_field_name("right").map(|r| r.id()) != Some(n.id()) {
                        return false;
                    }
                    n = p;
                }
                "init_declarator" => {
                    if p.child_by_field_name("value").map(|r| r.id()) != Some(n.id()) {
                        return false;
                    }
                    n = p;
                }
                // An initialiser is evaluated before the declaration ends.
                "declaration" => return true,
                "argument_list" => {
                    let Some(outer) =
                        p.parent().filter(|o| o.kind() == "call_expression")
                    else {
                        return false;
                    };
                    if outer.child_by_field_name("arguments").map(|a| a.id())
                        != Some(p.id())
                    {
                        return false;
                    }
                    let Some(f) = outer.child_by_field_name("function") else {
                        return false;
                    };
                    let byte = outer.start_byte() as u32;
                    if self.supplying_callee_may_be_macro(f, byte) {
                        return false;
                    }
                    n = outer;
                }
                "sizeof_expression"
                | "alignof_expression"
                | "generic_expression"
                | "offsetof_expression" => return false,
                // A condition is evaluated (per iteration for a loop).
                "condition_clause" => return true,
                "if_statement" | "while_statement" | "for_statement"
                | "switch_statement" | "do_statement" => {
                    let condition = p.child_by_field_name("condition").map(|c| c.id())
                        == Some(n.id());
                    let update = p.kind() == "for_statement"
                        && p.child_by_field_name("update").map(|u| u.id())
                            == Some(n.id());
                    return condition || update;
                }
                "binary_expression"
                | "unary_expression"
                | "subscript_expression"
                | "field_expression"
                | "cast_expression"
                | "conditional_expression"
                | "comma_expression"
                | "call_expression"
                | "initializer_list"
                | "initializer_pair"
                | "pointer_expression" => n = p,
                _ => return false,
            }
        }
        false
    }

    /// The enclosing call's designator can only be a macro if it is a
    /// name (a field call's final name included) with a same-file define,
    /// or an identifier where any earlier include could have defined one.
    /// A `(*expr)(…)` designator can never be a macro.
    fn supplying_callee_may_be_macro(&self, f: Node, byte: u32) -> bool {
        let name = match f.kind() {
            "identifier" => self.text(f),
            "field_expression" => match f.child_by_field_name("field") {
                Some(n) => self.text(n),
                None => return true,
            },
            _ => return false,
        };
        self.macro_could_intercept(name, byte)
            || (f.kind() == "identifier"
                && self.earliest_include.is_some_and(|b| b < byte))
    }

    /// Drop the pending sites the parameter's reassignment or address
    /// escape precedes, keep the rest with their arguments, and apply the
    /// function's owner byte.
    fn finish_function(&mut self) {
        let Some(ctx) = self.fns.pop() else {
            return;
        };
        let mut taints = ctx.taints;
        taints.sort_unstable();
        for site in ctx.pending {
            if taints
                .iter()
                .any(|(p, t)| *p == site.param_start && *t < site.site_byte)
            {
                continue;
            }
            self.out.callback_args.extend(site.args);
            self.out.callback_sites.push(CCallbackSite {
                name: site.name,
                position: site.position,
                owner_byte: ctx.owner_byte,
                site_byte: site.site_byte,
                site_line: site.site_line,
            });
        }
    }

    /// A call whose callee may be a macro can rewrite a formal it is
    /// handed (`#define RESET(x) x = other; RESET(cb);`), which the walk
    /// cannot see. Every parameter among its bare arguments is tainted
    /// from the call on.
    fn taint_macro_written_args(&mut self, node: Node) {
        if self.fns.is_empty() {
            return;
        }
        let Some(func) = node.child_by_field_name("function") else {
            return;
        };
        let byte = node.start_byte() as u32;
        if !self.supplying_callee_may_be_macro(func, byte) {
            return;
        }
        let Some(args) = node.child_by_field_name("arguments") else {
            return;
        };
        let mut c = args.walk();
        for arg in args.named_children(&mut c) {
            if arg.kind() == "comment" {
                continue;
            }
            let Some(value) = stored_name(arg) else {
                continue;
            };
            let at = value.start_byte() as u32;
            let Some(b) = self.binding_at(self.text(value), at) else {
                continue;
            };
            if b.param_index.is_some() {
                let param = b.start_byte;
                self.fns.last_mut().unwrap().taints.push((param, byte));
            }
        }
    }

    /// Reassignment (`cb = f`, `cb += 1`, `cb++`) or an address escape
    /// (`&cb`) of a formal at this identifier: from here on the binding's
    /// value is unknown. A shadowing local resolves to its own binding and
    /// taints nothing.
    fn maybe_taint(&mut self, node: Node) {
        if self.fns.is_empty() {
            return;
        }
        // `(cb) = f` / `&(cb)` put the identifier under parentheses.
        let mut n = node;
        for _ in 0..8 {
            let Some(p) = n.parent() else {
                return;
            };
            if p.kind() != "parenthesized_expression"
                || sole_code_child(p).map(|c| c.id()) != Some(n.id())
            {
                break;
            }
            n = p;
        }
        let Some(p) = n.parent() else {
            return;
        };
        let tainted = match p.kind() {
            "assignment_expression" => {
                p.child_by_field_name("left").map(|l| l.id()) == Some(n.id())
            }
            "update_expression" => true,
            "pointer_expression" => {
                p.child_by_field_name("operator").map(|o| self.text(o)) == Some("&")
                    && p.child_by_field_name("argument").map(|a| a.id()) == Some(n.id())
            }
            _ => false,
        };
        if !tainted {
            return;
        }
        let byte = node.start_byte() as u32;
        let Some(b) = self.binding_at(self.text(node), byte) else {
            return;
        };
        if b.param_index.is_none() {
            return;
        }
        self.fns
            .last_mut()
            .unwrap()
            .taints
            .push((b.start_byte, byte));
    }

    /// The typed arguments of a call written `NAME(…)`: a macro body may
    /// use one as a receiver. Which formal it is only the resolved macro
    /// knows, so every eligible position is kept. Ordinary calls whose
    /// name is no macro simply never match.
    fn record_macro_actuals(&mut self, node: Node) {
        if self.inactive(node) {
            return;
        }
        let Some(func) = node.child_by_field_name("function") else {
            return;
        };
        if func.kind() != "identifier" {
            return;
        }
        let Some(args_node) = node.child_by_field_name("arguments") else {
            return;
        };
        let macro_name = self.text(func);
        if macro_name.is_empty() {
            return;
        }
        let mut actuals = Vec::new();
        let mut position = 0u32;
        let mut c = args_node.walk();
        for arg in args_node.named_children(&mut c) {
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
            let local_store = if projection.is_none() {
                self.local_store_witness(node, &root.name, &binding, None, None)
            } else {
                None
            };
            actuals.push(CMacroActual {
                position: at,
                recv: binding.ty,
                projection,
                address_of,
                local_store,
            });
        }
        if !actuals.is_empty() {
            let mut args = Vec::with_capacity(position as usize);
            let mut c = args_node.walk();
            for arg in args_node.named_children(&mut c) {
                if arg.kind() == "comment" {
                    continue;
                }
                let text = self.text(arg);
                args.push(if text.len() <= 512 {
                    text.trim().to_string()
                } else {
                    String::new()
                });
            }
            let macro_name = macro_name.to_string();
            let included_owner = self.guards.as_ref().and_then(|guards| {
                let mut n = node
                    .parent()
                    .filter(|n| n.kind() == "expression_statement")?;
                while n.kind() != "function_definition" {
                    n = n.parent()?;
                }
                (guards.active_between(node, n) == Active::Yes)
                    .then(|| self.fns.last().map(|f| f.owner_byte))
                    .flatten()
            });
            self.out.macro_calls.push(CMacroCall {
                macro_name,
                included_owner,
                args,
                site_byte: node.start_byte() as u32,
                site_line: (node.start_position().row as u32) + 1,
                actuals,
            });
        }
    }

    /// The site byte of a store that is guaranteed to leave `root.field`
    /// holding a value at `call`: a bare local `struct s root;` directly
    /// followed by `root.field = value;`, then by exactly this standalone
    /// or returned call, all in one compound. Nothing can escape the
    /// local between the three statements, and an unaliased, uninitialised
    /// by-value declaration proves no earlier escape. `field` is checked
    /// for an ordinary call; a macro actual has no field to check yet, so
    /// its store is kept for the expander to match.
    ///
    /// Every call argument must be side-effect free: its evaluation order
    /// against the call designator is unspecified, and a call or assignment
    /// there could overwrite the field before it is read. Anything the
    /// walk does not recognise stays `None`.
    fn local_store_witness(
        &self,
        call: Node,
        root: &str,
        binding: &Binding,
        field: Option<&str>,
        index: Option<u32>,
    ) -> Option<u32> {
        let stmt = call_statement(call)?;
        if stmt.parent()?.kind() != "compound_statement" {
            return None;
        }
        let store_stmt = previous_plain_sibling(stmt)?;
        let assign = sole_named_child(store_stmt)?;
        if store_stmt.kind() != "expression_statement"
            || assign.kind() != "assignment_expression"
            || self.text(assign.child_by_field_name("operator")?) != "="
        {
            return None;
        }
        let mut left = assign.child_by_field_name("left")?;
        // An indexed call is only witnessed by an indexed store at the
        // same proved element.
        if index.is_some() {
            if left.kind() != "subscript_expression" {
                return None;
            }
            let store_index = left
                .child_by_field_name("index")
                .and_then(|i| literal_u32(i, self.src));
            if store_index != index {
                return None;
            }
            left = unwrap_parens(left.child_by_field_name("argument")?);
        }
        if left.kind() != "field_expression" {
            return None;
        }
        let recv = left.child_by_field_name("argument")?;
        if recv.kind() != "identifier" || self.text(recv) != root {
            return None;
        }
        if field.is_some_and(|f| {
            left.child_by_field_name("field")
                .is_none_or(|n| self.text(n) != f)
        }) {
            return None;
        }
        if left
            .child_by_field_name("operator")
            .is_none_or(|op| self.text(op) != ".")
        {
            return None;
        }
        let value = stored_name(assign.child_by_field_name("right")?)?;
        let value = self.text(value);
        let store_byte = assign.start_byte() as u32;
        if !call_args_safe(call)
            || contains_preproc(call)
            || self.preprocessor_could_rename(store_byte, root, field, value)
            || (field.is_some() && self.argument_identifier_is_defined(call, store_byte))
        {
            return None;
        }
        if !same_binding(&self.binding_at(root, store_byte)?, binding) {
            return None;
        }
        let decl = previous_plain_sibling(store_stmt)?;
        if !self.simple_local_declaration(decl, root, binding) {
            return None;
        }
        Some(store_byte)
    }

    /// A substitution before the store could have rewritten a token the
    /// witness relies on: any include (a header can define anything), an
    /// object-like macro of the local, the stored name, or the field. With
    /// no known field (a macro actual) every object-like macro before the
    /// store is a risk; a function-like macro could only intercept the
    /// ordinary call's `field(`.
    fn preprocessor_could_rename(
        &self,
        store_byte: u32,
        root: &str,
        field: Option<&str>,
        value: &str,
    ) -> bool {
        let before = |bytes: Option<&u32>| bytes.is_some_and(|b| *b < store_byte);
        if before(self.earliest_include.as_ref())
            || self
                .object_defines
                .get(root)
                .is_some_and(|b| *b < store_byte)
            || self
                .object_defines
                .get(value)
                .is_some_and(|b| *b < store_byte)
        {
            return true;
        }
        match field {
            // With no known field every object-like macro is a risk.
            None => self.object_defines.values().any(|b| *b < store_byte),
            Some(f) => {
                self.object_defines.get(f).is_some_and(|b| *b < store_byte)
                    || self
                        .function_defines
                        .get(f)
                        .is_some_and(|b| *b < store_byte)
            }
        }
    }

    /// An argument spelled as an object-like macro may expand to a call or
    /// assignment the walk cannot see. A macro actual already bails on any
    /// object-like macro (its field is unknown), so this is only needed for
    /// an ordinary written call. Cost is bounded by the argument list.
    fn argument_identifier_is_defined(&self, call: Node, store_byte: u32) -> bool {
        let Some(args) = call.child_by_field_name("arguments") else {
            return false;
        };
        let mut pending = vec![args];
        while let Some(n) = pending.pop() {
            if n.kind() == "identifier"
                && self
                    .object_defines
                    .get(self.text(n))
                    .is_some_and(|b| *b < store_byte)
            {
                return true;
            }
            let mut c = n.walk();
            pending.extend(n.named_children(&mut c));
        }
        false
    }

    /// `struct s root;` — one declarator, a direct tag or anonymous
    /// aggregate with no alias, no initialiser and no qualifier or storage
    /// class. The binding must be this declaration's own, by value.
    fn simple_local_declaration(
        &self,
        decl: Node,
        root: &str,
        binding: &Binding,
    ) -> bool {
        if decl.kind() != "declaration"
            || binding.ty.stars != 0
            || !matches!(binding.ty.base, CTypeBase::Tag { .. } | CTypeBase::Anon(_))
        {
            return false;
        }
        let Some(ty) = decl.child_by_field_name("type") else {
            return false;
        };
        if !matches!(ty.kind(), "struct_specifier" | "union_specifier") {
            return false;
        }
        let Some(declarator) = decl.child_by_field_name("declarator") else {
            return false;
        };
        if declarator.kind() != "identifier" || self.text(declarator) != root {
            return false;
        }
        let mut c = decl.walk();
        let mut named = decl.named_children(&mut c);
        if named.next().map(|n| n.id()) != Some(ty.id())
            || named.next().map(|n| n.id()) != Some(declarator.id())
            || named.next().is_some()
        {
            return false;
        }
        binding.start_byte == declarator.start_byte() as u32
            && self
                .binding_at(root, declarator.start_byte() as u32)
                .is_some_and(|b| same_binding(&b, binding))
    }

    /// The innermost typed binding of `name` in scope at `byte`; `None`
    /// when there is none or two declarations tie with different types.
    fn binding_at(&self, name: &str, byte: u32) -> Option<Binding> {
        binding_named_at(&self.bindings, name, byte)
    }
}

/// The innermost typed binding of `name` in scope at `byte`; `None` when
/// there is none or two declarations tie with different types.
fn binding_named_at(bindings: &[Binding], name: &str, byte: u32) -> Option<Binding> {
    let mut best: Option<&Binding> = None;
    for b in bindings {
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

/// Push one [`CCallbackArg`] per proven bare `f` / `&f` argument of
/// `node`, at its written position. `callee` stays exactly as written so
/// the resolver can find that callee's own edge; the callee text is only
/// materialised once an argument qualifies. A locally shadowed name and a
/// name a macro may have rewritten are not proven. An argument's position
/// only holds while every argument before it is one the preprocessor
/// cannot split on a top-level comma, so recording stops at the first
/// earlier argument that is not.
fn push_callback_values(
    node: Node,
    src: &[u8],
    object_defines: &HashMap<String, u32>,
    earliest_include: Option<u32>,
    bindings: &[Binding],
    out: &mut Vec<CCallbackArg>,
) {
    let Some(args) = node.child_by_field_name("arguments") else {
        return;
    };
    let mut position = 0u32;
    let mut written: Option<String> = None;
    let site_byte = node.start_byte() as u32;
    let mut stable = true;
    let mut c = args.walk();
    for arg in args.named_children(&mut c) {
        if arg.kind() == "comment" {
            continue;
        }
        if !stable {
            break;
        }
        let at = position;
        position += 1;
        stable = actual_comma_safe(arg, src, object_defines, earliest_include);
        let Some(value_node) = stored_name(arg) else {
            continue;
        };
        let value = value_node.utf8_text(src).unwrap_or("");
        let byte = value_node.start_byte() as u32;
        if value.is_empty()
            || object_defines.get(value).is_some_and(|b| *b < byte)
            || binding_named_at(bindings, value, byte)
                .is_some_and(|b| b.end_byte != u32::MAX)
        {
            continue;
        }
        let callee = written.get_or_insert_with(|| {
            node.child_by_field_name("function")
                .and_then(|f| f.utf8_text(src).ok())
                .unwrap_or("")
                .to_string()
        });
        out.push(CCallbackArg {
            callee: callee.clone(),
            position: at,
            value: value.to_string(),
            site_byte,
            from_macro: false,
        });
    }
}

/// The preprocessor's argument scanner only tracks parentheses: a
/// parenthesised expression or a literal cannot become a top-level comma,
/// while an invocation, an operator spell or a braced initialiser can. A
/// bare identifier only matters when a macro can rewrite it — a
/// function-like macro without its opening paren does not expand, so an
/// earlier include or an object-like definition is what makes the name
/// unsafe. Only the safe shapes keep later positions stable.
fn actual_comma_safe(
    node: Node,
    src: &[u8],
    object_defines: &HashMap<String, u32>,
    earliest_include: Option<u32>,
) -> bool {
    match node.kind() {
        "parenthesized_expression"
        | "number_literal"
        | "string_literal"
        | "char_literal"
        | "concatenated_string"
        | "true"
        | "false" => true,
        "identifier" => token_cannot_expand(
            node.utf8_text(src).unwrap_or(""),
            node.start_byte() as u32,
            object_defines,
            earliest_include,
        ),
        _ => false,
    }
}

/// No known macro can replace this token: no include precedes it and no
/// object-like definition of the name does.
fn token_cannot_expand(
    name: &str,
    byte: u32,
    object_defines: &HashMap<String, u32>,
    earliest_include: Option<u32>,
) -> bool {
    earliest_include.is_none_or(|i| i >= byte)
        && !object_defines.get(name).is_some_and(|b| *b < byte)
}

/// The receiver, field and optional constant element index of a call
/// designator or store target: `p->f`, `p->f[i]`, `p.f[...]`. A negative
/// or non-literal index keeps `array` but no index.
fn field_and_index(
    node: Node,
    src: &[u8],
) -> Option<(RecvField, RecvIdent, bool, bool, Option<u32>)> {
    if node.kind() == "subscript_expression" {
        let argument = unwrap_parens(node.child_by_field_name("argument")?);
        let (field, recv, arrow) = field_target(argument, src)?;
        let index = node
            .child_by_field_name("index")
            .and_then(|i| literal_u32(i, src));
        return Some((field, recv, arrow, true, index));
    }
    let (field, recv, arrow) = field_target(node, src)?;
    Some((field, recv, arrow, false, None))
}

/// A store target through any number of typed members:
/// `e->normal.enc.utf8Convert`, plus an optional constant element index.
/// The root stays the first identifier; the members in between are the
/// projection, resolved against each declaration's own aggregate.
fn store_target(
    node: Node,
    src: &[u8],
) -> Option<(
    RecvField,
    RecvIdent,
    Vec<(String, bool)>,
    bool,
    bool,
    Option<u32>,
)> {
    if node.kind() == "subscript_expression" {
        let argument = unwrap_parens(node.child_by_field_name("argument")?);
        let (field, recv, projection, arrow) = projected_field_target(argument, src)?;
        let index = node
            .child_by_field_name("index")
            .and_then(|i| literal_u32(i, src));
        return Some((field, recv, projection, arrow, true, index));
    }
    let (field, recv, projection, arrow) = projected_field_target(node, src)?;
    Some((field, recv, projection, arrow, false, None))
}

/// The same, with the root identifier and the member chain below the
/// final field. A bare `p->f` has an empty chain; only direct field
/// syntax is followed (a pointer or call in the middle stays a hazard).
fn projected_field_target(
    node: Node,
    src: &[u8],
) -> Option<(RecvField, RecvIdent, Vec<(String, bool)>, bool)> {
    let mut steps: Vec<(String, bool)> = Vec::new();
    let mut cur = node;
    for _ in 0..8 {
        if cur.kind() != "field_expression" {
            return None;
        }
        let field = cur.child_by_field_name("field")?;
        let arg = cur.child_by_field_name("argument")?;
        let arrow = cur
            .child_by_field_name("operator")
            .map(|op| op.utf8_text(src).unwrap_or("") == "->")
            .unwrap_or(false);
        steps.push((field.utf8_text(src).unwrap_or("").to_string(), arrow));
        if arg.kind() != "identifier" {
            cur = arg;
            continue;
        }
        if steps.len() > 8 {
            return None;
        }
        steps.reverse();
        let (final_field, final_arrow) = steps.pop()?;
        return Some((
            RecvField { name: final_field },
            RecvIdent {
                name: arg.utf8_text(src).unwrap_or("").to_string(),
            },
            steps,
            final_arrow,
        ));
    }
    None
}

/// A written array bound, designator or call-site index (not an expression).
fn literal_u32(node: Node, src: &[u8]) -> Option<u32> {
    if node.kind() != "number_literal" {
        return None;
    }
    cgg_core::indirect_c::slot_index(node.utf8_text(src).ok()?)
}

/// One entry per array dimension the declarator writes, the literal bound
/// when it has one. `[XML_N_STATES]` stays `None`; the bound is only used
/// to sanity-check an index, never to guess a slot.
fn array_dims(mut n: Node, src: &[u8]) -> Vec<Option<u32>> {
    let mut out = Vec::new();
    for _ in 0..16 {
        match n.kind() {
            "array_declarator" => {
                out.push(
                    n.child_by_field_name("size")
                        .and_then(|s| literal_u32(s, src)),
                );
                n = match n
                    .child_by_field_name("declarator")
                    .or_else(|| n.named_children(&mut n.walk()).last())
                {
                    Some(d) => d,
                    None => break,
                };
            }
            "pointer_declarator"
            | "parenthesized_declarator"
            | "attributed_declarator"
            | "init_declarator"
            | "function_declarator" => {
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
    out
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

/// The formal a call designator invokes: a bare identifier (`cb(…)`) or a
/// parenthesised dereference of one (`(*cb)(…)`).
fn callback_callee<'t>(func: Node<'t>, src: &[u8]) -> Option<Node<'t>> {
    let f = unwrap_parens(func);
    match f.kind() {
        "identifier" => Some(f),
        "pointer_expression" => {
            let op = f.child_by_field_name("operator")?;
            if op.utf8_text(src).ok()? != "*" {
                return None;
            }
            let inner = unwrap_parens(f.child_by_field_name("argument")?);
            (inner.kind() == "identifier").then_some(inner)
        }
        _ => None,
    }
}

/// The formal's declared type is one a call is valid through: a declared
/// function pointer, a function type (`void cb(int)`, which decays), or a
/// typedef (a callable one from an include cannot be checked here, and a
/// call through a non-callable one would not compile).
fn parameter_is_callable(declarator: Node, base: &CTypeBase) -> bool {
    declared_function_pointer(declarator)
        || matches!(base, CTypeBase::Alias(_))
        || contains_kind(declarator, "function_declarator")
}

/// The sole named child, ignoring comments.
fn sole_code_child(node: Node) -> Option<Node> {
    let mut c = node.walk();
    let mut found = None;
    for n in node.named_children(&mut c) {
        if n.kind() == "comment" {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(n);
    }
    found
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
            "pointer_declarator" => return pointer_depth(d) == 1,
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

fn same_binding(a: &Binding, b: &Binding) -> bool {
    a.name == b.name
        && a.ty == b.ty
        && a.start_byte == b.start_byte
        && a.end_byte == b.end_byte
}

/// The statement an invocation's value sits in when it is used nowhere
/// else: `call;`, `(call);` or `return call;`. Anything else (an
/// assignment, a condition, another call's argument) leaves the call out.
fn call_statement(mut call: Node) -> Option<Node> {
    loop {
        let parent = call.parent()?;
        if parent.kind() != "parenthesized_expression" {
            if !matches!(parent.kind(), "expression_statement" | "return_statement") {
                return None;
            }
            let only = sole_named_child(parent)?;
            return (only.id() == call.id()).then_some(parent);
        }
        if sole_named_child(parent)?.id() != call.id() {
            return None;
        }
        call = parent;
    }
}

fn sole_named_child(node: Node) -> Option<Node> {
    let mut c = node.walk();
    let mut named = node.named_children(&mut c);
    let first = named.next()?;
    named.next().is_none().then_some(first)
}

/// The previous sibling statement, ignoring comments. A preprocessor
/// directive is a sibling and stops the walk, so a conditional between the
/// statements is never assumed away.
fn previous_plain_sibling(node: Node) -> Option<Node> {
    let mut cur = node.prev_sibling();
    while let Some(n) = cur {
        if n.kind() != "comment" {
            return Some(n);
        }
        cur = n.prev_sibling();
    }
    None
}

/// Every invocation argument is side-effect free. Evaluation order against
/// the designator is unspecified, so a call, assignment, update or comma in
/// an argument could write the field before it is read.
fn call_args_safe(call: Node) -> bool {
    let Some(args) = call.child_by_field_name("arguments") else {
        return true;
    };
    let mut c = args.walk();
    args.named_children(&mut c).all(side_effect_free)
}

fn side_effect_free(node: Node) -> bool {
    if matches!(
        node.kind(),
        "call_expression"
            | "assignment_expression"
            | "update_expression"
            | "comma_expression"
    ) {
        return false;
    }
    let mut c = node.walk();
    node.named_children(&mut c).all(side_effect_free)
}

fn contains_preproc(node: Node) -> bool {
    if node.kind().starts_with("preproc") {
        return true;
    }
    let mut c = node.walk();
    node.named_children(&mut c).any(contains_preproc)
}

/// The type specifier of a declaration, below storage class, qualifier
/// and sized-type wrappers, without descending into the declarator. A
/// primitive type is `Other`.
fn find_type_node(node: Node) -> Option<Node> {
    let mut c = node.walk();
    for n in node.named_children(&mut c) {
        match n.kind() {
            "struct_specifier" | "union_specifier" | "type_identifier"
            | "primitive_type" => {
                return Some(n);
            }
            "init_declarator" | "declarator" => return None,
            "storage_class_specifier"
            | "type_qualifier"
            | "sized_type_specifier"
            | "attribute_specifier"
            | "attributed_specifier"
            | "ms_declspec_modifier" => {
                if let Some(found) = find_type_node(n) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

/// The items of one brace list, in source order.
fn init_items(list: Node, src: &[u8]) -> Vec<CInitItem> {
    let mut out = Vec::new();
    let mut c = list.walk();
    for item in list.named_children(&mut c) {
        if item.kind() == "comment" {
            continue;
        }
        out.push(init_item(item, src));
    }
    out
}

/// One initializer item, with a designator chain folded around its value.
fn init_item(node: Node, src: &[u8]) -> CInitItem {
    let byte = node.start_byte() as u32;
    match node.kind() {
        "initializer_list" => CInitItem::List(init_items(node, src)),
        "initializer_pair" => {
            let Some(value) = node.child_by_field_name("value") else {
                return CInitItem::Other;
            };
            let mut cur = init_item(value, src);
            let mut c = node.walk();
            let designators: Vec<Node> =
                node.children_by_field_name("designator", &mut c).collect();
            for des in designators.into_iter().rev() {
                cur = match des.kind() {
                    "field_designator" => {
                        let Some(name) = des.named_child(0) else {
                            return CInitItem::Other;
                        };
                        CInitItem::Field {
                            name: name.utf8_text(src).unwrap_or("").to_string(),
                            byte,
                            value: Box::new(cur),
                        }
                    }
                    "subscript_designator" => {
                        let Some(expr) = des.named_child(0) else {
                            return CInitItem::Other;
                        };
                        let index = match expr.kind() {
                            "number_literal" => match literal_u32(expr, src) {
                                Some(i) => CInitIndex::Literal(i),
                                None => return CInitItem::Other,
                            },
                            "identifier" => CInitIndex::Macro(
                                expr.utf8_text(src).unwrap_or("").to_string(),
                            ),
                            _ => return CInitItem::Other,
                        };
                        CInitItem::Index {
                            index,
                            byte,
                            value: Box::new(cur),
                        }
                    }
                    "subscript_range_designator" => {
                        let whole = des.utf8_text(src).unwrap_or("").to_string();
                        let whole = whole
                            .trim()
                            .trim_start_matches('[')
                            .trim_end_matches(']')
                            .to_string();
                        CInitItem::Index {
                            index: CInitIndex::Macro(whole),
                            byte,
                            value: Box::new(cur),
                        }
                    }
                    _ => return CInitItem::Other,
                };
            }
            cur
        }
        "identifier" => CInitItem::Name {
            name: node.utf8_text(src).unwrap_or("").to_string(),
            byte,
        },
        "pointer_expression" => {
            let is_ref = node
                .child_by_field_name("operator")
                .is_some_and(|op| op.utf8_text(src).unwrap_or("") == "&");
            match node.child_by_field_name("argument").map(unwrap_parens) {
                Some(arg) if is_ref && arg.kind() == "identifier" => CInitItem::Name {
                    name: arg.utf8_text(src).unwrap_or("").to_string(),
                    byte,
                },
                _ => CInitItem::Other,
            }
        }
        "call_expression" => {
            let Some(func) = node.child_by_field_name("function") else {
                return CInitItem::Other;
            };
            if func.kind() != "identifier" {
                return CInitItem::Other;
            }
            CInitItem::Macro {
                name: func.utf8_text(src).unwrap_or("").to_string(),
                args: node
                    .child_by_field_name("arguments")
                    .and_then(|a| a.utf8_text(src).ok())
                    .unwrap_or("")
                    .to_string(),
                byte,
            }
        }
        _ => CInitItem::Other,
    }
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

/// The name of a function-typed parameter declarator, which
/// [`declared_name`] only follows through a parenthesised (pointer) layer:
/// `void cb(int)`, `void *cb(void)`.
fn function_type_name(mut n: Node) -> Option<Node> {
    for _ in 0..8 {
        match n.kind() {
            "identifier" => return Some(n),
            "function_declarator" | "pointer_declarator" | "attributed_declarator" => {
                n = n.child_by_field_name("declarator")?;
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
        collect_src_profile(text, None)
    }

    fn collect_src_profile(
        text: &str,
        profile: Option<&std::collections::BTreeMap<String, Option<i64>>>,
    ) -> CIndirectFacts {
        let mut p = tree_sitter::Parser::new();
        p.set_language(&tree_sitter_c::LANGUAGE.into()).unwrap();
        let tree = p.parse(text, None).unwrap();
        let guards = profile.map(|p| {
            crate::plugins::c_profile::Guards::new(tree.root_node(), text.as_bytes(), p)
        });
        collect(&tree, text.as_bytes(), guards, &[])
    }

    fn sites_with(profile: &[(&str, Option<i64>)], text: &str) -> Vec<CFieldSite> {
        let profile: std::collections::BTreeMap<String, Option<i64>> = profile
            .iter()
            .map(|(k, v)| ((*k).to_string(), *v))
            .collect();
        collect_src_profile(text, Some(&profile)).sites
    }

    #[test]
    fn a_nested_store_keeps_the_chain_and_its_root_type() {
        let text = "struct inner { void (*f)(void); };\nstruct outer { struct inner i; };\nvoid h(void) {}\nvoid g(struct outer *o){ o->i.f = h; }\nvoid d(struct inner *p){ p->f(); }\n";
        let f = collect_src(text);
        let [store] = f.stores.as_slice() else {
            panic!("stores={:?}", f.stores)
        };
        assert_eq!(store.field, "f");
        assert!(!store.arrow);
        assert_eq!(store.projection, [("i".to_string(), true)]);
        assert_eq!(
            store.recv.base,
            CTypeBase::Tag {
                name: "outer".into(),
                union: false
            }
        );
        let [site] = f.sites.as_slice() else {
            panic!("sites={:?}", f.sites)
        };
        assert_eq!(site.field, "f");
        assert_eq!(site.projection, None);
    }

    #[test]
    fn a_profile_drops_only_a_provably_inactive_field_site() {
        let text = "struct S { int (*f)(void); };\nvoid g(struct S *s) {\n#ifdef X\n s->f();\n#endif\n}\n";
        assert_eq!(sites_with(&[("X", None)], text).len(), 0);
        assert_eq!(sites_with(&[("X", Some(1))], text).len(), 1);
        assert_eq!(sites_with(&[], text).len(), 1);
    }

    #[test]
    fn a_profile_drops_a_site_under_a_disabled_else() {
        let text = "struct S { int (*f)(void); };\nvoid g(struct S *s) {\n#ifdef X\na();\n#else\n s->f();\n#endif\n}\n";
        assert_eq!(sites_with(&[("X", Some(1))], text).len(), 0);
        assert_eq!(sites_with(&[("X", None)], text).len(), 1);
    }

    #[test]
    fn an_unknown_arm_or_redefinition_keeps_the_site() {
        let text = "struct S { int (*f)(void); };\nvoid g(struct S *s) {\n#if X && Y\n s->f();\n#endif\n}\n";
        assert_eq!(sites_with(&[("X", Some(1))], text).len(), 1);
        let text = "#undef X\nstruct S { int (*f)(void); };\nvoid g(struct S *s) {\n#ifdef X\n s->f();\n#endif\n}\n";
        assert_eq!(sites_with(&[("X", Some(1))], text).len(), 1);
    }

    #[test]
    fn a_profile_drops_a_macro_call_candidate_under_the_same_rule() {
        let text = "#define U(e) ((e)->f())\nstruct S { int (*f)(void); };\nvoid g(struct S *s) {\n#ifndef K\n U(s);\n#endif\n}\n";
        let calls = |profile: &[(&str, Option<i64>)]| {
            let profile: std::collections::BTreeMap<String, Option<i64>> = profile
                .iter()
                .map(|(k, v)| ((*k).to_string(), *v))
                .collect();
            collect_src_profile(text, Some(&profile)).macro_calls.len()
        };
        assert_eq!(calls(&[("K", Some(1))]), 0);
        assert_eq!(calls(&[("K", None)]), 1);
        let mut p = tree_sitter::Parser::new();
        p.set_language(&tree_sitter_c::LANGUAGE.into()).unwrap();
        let tree = p.parse(text, None).unwrap();
        assert_eq!(
            collect(&tree, text.as_bytes(), None, &[]).macro_calls.len(),
            1
        );
    }

    fn map(
        profile: &[(&str, Option<i64>)],
    ) -> std::collections::BTreeMap<String, Option<i64>> {
        profile
            .iter()
            .map(|(k, v)| ((*k).to_string(), *v))
            .collect()
    }

    #[test]
    fn a_getter_keeps_outer_certainty_and_static_storage() {
        let text = "struct O { int m; };\nstruct E { void (*f)(void); };\nstatic struct O o;\nstatic struct E *get(void) { return &o.m; }\n";
        let facts = collect_src_profile(text, Some(&map(&[])));
        assert_eq!(facts.getters.len(), 1);
        assert!(facts.getters[0].outer_certain);
        assert!(facts.getters[0].file_local);
        assert!(!facts.getters[0].uncertain);
    }

    #[test]
    fn a_getter_in_a_disabled_arm_is_dropped_and_an_unknown_outer_arm_is_marked() {
        let text = "struct O { int m; };\nstruct E { void (*f)(void); };\nstatic struct O o;\n#ifdef B\nstatic struct E *get(void) { return &o.m; }\n#endif\n";
        assert_eq!(
            collect_src_profile(text, Some(&map(&[("B", None)])))
                .getters
                .len(),
            0
        );
        let facts = collect_src_profile(text, Some(&map(&[])));
        assert_eq!(facts.getters.len(), 1);
        assert!(!facts.getters[0].outer_certain);
    }

    #[test]
    fn a_return_in_a_disabled_arm_is_dropped() {
        let text = "struct O { int m; };\nstruct E { void (*f)(void); };\nstatic struct O o;\nstatic struct E *get(void) {\n#ifdef A\n return &o.m;\n#endif\n}\n";
        assert_eq!(
            collect_src_profile(text, Some(&map(&[("A", None)])))
                .getters
                .len(),
            0
        );
        let facts = collect_src_profile(text, Some(&map(&[("A", Some(1))])));
        assert_eq!(facts.getters.len(), 1);
        assert!(facts.getters[0].outer_certain);
        assert!(!facts.getters[0].uncertain);
    }

    #[test]
    fn an_alias_expands_only_a_whole_identifier() {
        let head = "void real(void);\nstruct S { void (*f)(void); };\n";
        let body = "void g(struct S *p) { p->f = A(); }\n";
        let callee = |define: &str| {
            let text = format!("{define}{head}{body}");
            collect_src_profile(&text, Some(&map(&[])))
                .call_stores
                .first()
                .and_then(|c| c.callee.clone())
        };
        assert_eq!(callee("#define A real\n").as_deref(), Some("real"));
        assert_eq!(callee("#define A (real)\n"), None);
        assert_eq!(callee("#define A real \n#undef A\n"), None);
    }

    #[test]
    fn an_alias_under_an_unknown_arm_abstains() {
        let text = "#ifdef X\n#define A one\n#else\n#define A two\n#endif\nvoid one(void);\nvoid two(void);\nstruct S { void (*f)(void); };\nvoid g(struct S *p) { p->f = A(); }\n";
        let callee = |profile: &[(&str, Option<i64>)]| {
            collect_src_profile(text, Some(&map(profile)))
                .call_stores
                .first()
                .and_then(|c| c.callee.clone())
        };
        assert_eq!(callee(&[]), None);
        assert_eq!(callee(&[("X", Some(1))]).as_deref(), Some("one"));
        assert_eq!(callee(&[("X", None)]).as_deref(), Some("two"));
    }

    #[test]
    fn an_unknown_builder_override_is_marked_unproven() {
        use crate::LanguagePlugin;
        let build = |profile: &[(&str, Option<i64>)]| {
            let mut p = tree_sitter::Parser::new();
            p.set_language(&tree_sitter_c::LANGUAGE.into()).unwrap();
            let text = "#ifdef X\n#define NS(x) x##NS\n#endif\n#include \"t.c\"\n";
            let tree = p.parse(text, None).unwrap();
            let profile = map(profile);
            let ctx = crate::ExtractCtx::plain()
                .with_indirect_calls(true)
                .for_c_profile(Some(&profile));
            super::super::c::CPlugin.extract(
                &ctx,
                cgg_core::ids::FileId::new(0),
                std::path::Path::new("/t/u.c"),
                &tree,
                text.as_bytes(),
            )
        };
        let unknown = build(&[]);
        let b = &unknown.c_indirect.as_deref().unwrap().include_builders[0];
        assert_eq!(b.name, "NS");
        assert!(b.unknown);
        let defined = build(&[("X", Some(1))]);
        let b = &defined.c_indirect.as_deref().unwrap().include_builders[0];
        assert!(!b.unknown);
        assert_eq!(b.suffix, "NS");
        let disabled = build(&[("X", None)]);
        assert!(
            disabled
                .c_indirect
                .as_deref()
                .unwrap()
                .include_builders
                .is_empty()
        );
    }

    #[test]
    fn a_pointer_returning_function_pointer_is_callable_and_pointer_to_pointer_is_not() {
        let f = collect_src(
            "struct E { const char *(PTRFASTCALL *skipS)(const int *a); const char **pp; int (**indirect)(int); };\n",
        );
        let member = |name: &str| {
            f.aggregates
                .iter()
                .flat_map(|a| &a.members)
                .find(|m| m.name == name)
                .unwrap()
        };
        let skip = member("skipS");
        assert!(skip.function_pointer);
        // One for the function pointer, one for its pointer return type.
        assert_eq!(skip.ty.stars, 2);
        let pp = member("pp");
        assert!(!pp.function_pointer);
        assert_eq!(pp.ty.stars, 2);
        assert!(!member("indirect").function_pointer);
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

    const STORE_DECL: &str = "struct s { void (*h)(void); void (*g)(void); int x; };\n";

    fn ordinary_local_store(body: &str) -> Option<Option<u32>> {
        let facts =
            collect_src(&(STORE_DECL.to_owned() + "void f(void) {\n" + body + "}\n"));
        facts.sites.first().map(|s| s.local_store)
    }

    fn macro_local_store(body: &str, position: usize) -> Option<Option<u32>> {
        let facts =
            collect_src(&(STORE_DECL.to_owned() + "void f(void) {\n" + body + "}\n"));
        facts
            .macro_calls
            .first()
            .and_then(|c| c.actuals.get(position))
            .map(|a| a.local_store)
    }

    #[test]
    fn adjacent_declaration_store_and_store_prove_a_local_field() {
        let body = "struct s o;\no.h = g;\no.h();\n";
        let facts =
            collect_src(&(STORE_DECL.to_owned() + "void f(void) {\n" + body + "}\n"));
        assert_eq!(facts.stores.len(), 1);
        assert_eq!(facts.sites[0].local_store, Some(facts.stores[0].site_byte));
        // A comment between the statements changes nothing.
        assert!(ordinary_local_store("struct s o; /* c */ o.h = g; o.h();\n").is_some());
        // A returned call is still standalone.
        let body = "struct s o;\no.h = g;\nreturn o.h();\n";
        let facts =
            collect_src(&(STORE_DECL.to_owned() + "void f(void) {\n" + body + "}\n"));
        assert_eq!(facts.sites[0].local_store, Some(facts.stores[0].site_byte));
    }

    #[test]
    fn ordinary_local_store_matches_the_field_only() {
        assert_eq!(
            ordinary_local_store("struct s o;\no.g = g;\no.h();\n"),
            Some(None)
        );
        assert_eq!(
            ordinary_local_store("struct s o;\no.h = g;\no.g();\n"),
            Some(None)
        );
    }

    #[test]
    fn macro_actual_keeps_a_candidate_store_byte() {
        let body = "struct s o;\no.g = g;\nM(o);\n";
        let facts =
            collect_src(&(STORE_DECL.to_owned() + "void f(void) {\n" + body + "}\n"));
        assert_eq!(facts.stores.len(), 1);
        assert_eq!(
            facts.macro_calls[0].actuals[0].local_store,
            Some(facts.stores[0].site_byte)
        );
        // The address is as good as the value, but a projection is not a
        // candidate: only the expander knows the body's final member.
        assert_eq!(
            macro_local_store("struct s o;\no.g = g;\nM(&o);\n", 0)
                .unwrap()
                .is_some(),
            true
        );
        assert_eq!(
            macro_local_store("struct s o;\no.g = g;\nM(o.g);\n", 0),
            Some(None)
        );
    }

    #[test]
    fn gaps_and_unsafe_use_fall_back() {
        // Not adjacent: an intervening statement.
        assert_eq!(
            ordinary_local_store("struct s o;\nint x = 0;\no.h = g;\no.h();\n"),
            Some(None)
        );
        // A conditional directive can pick another sequence.
        assert_eq!(
            ordinary_local_store("struct s o;\no.h = g;\n#if X\no.h();\n#endif\n"),
            Some(None)
        );
        // Assignment, update or any nested call (a zero-argument macro
        // included) in an argument may write the field first.
        assert_eq!(
            ordinary_local_store("struct s o;\no.h = g;\no.h(x++);\n"),
            Some(None)
        );
        assert_eq!(
            ordinary_local_store("struct s o;\no.h = g;\no.h(Z());\n"),
            Some(None)
        );
        // The invocation's value must not be used by a sibling expression.
        assert_eq!(
            ordinary_local_store("struct s o;\no.h = g;\nx = o.h();\n"),
            Some(None)
        );
        assert_eq!(
            macro_local_store("struct s o;\no.g = g;\nM(o, x++);\n", 0),
            Some(None)
        );
    }

    #[test]
    fn only_bare_unqualified_unaliased_by_value_declarations_prove_it() {
        assert_eq!(
            ordinary_local_store("struct s o = {0};\no.h = g;\no.h();\n"),
            Some(None)
        );
        assert_eq!(
            ordinary_local_store("const struct s o;\no.h = g;\no.h();\n"),
            Some(None)
        );
        assert_eq!(
            ordinary_local_store("static struct s o;\no.h = g;\no.h();\n"),
            Some(None)
        );
        assert_eq!(
            ordinary_local_store("typedef struct s S;\nS o;\no.h = g;\no.h();\n"),
            Some(None)
        );
        assert_eq!(
            ordinary_local_store("struct s *o;\no->h = g;\no->h();\n"),
            Some(None)
        );
    }

    #[test]
    fn the_three_statements_must_share_one_compound_and_binding() {
        // A nested call block has no preceding store sibling.
        assert_eq!(
            ordinary_local_store("struct s o;\no.h = g;\n{ o.h(); }\n"),
            Some(None)
        );
        // An outer object of the same name does not win over the adjacent
        // inner declaration.
        assert_eq!(
            ordinary_local_store("struct s o;\n{ struct s o; o.h = g; o.h(); }\n")
                .unwrap()
                .is_some(),
            true
        );
    }

    #[test]
    fn preprocessor_definitions_of_the_names_fall_back() {
        let with_define = |def: &str| {
            collect_src(
                &(def.to_owned()
                    + STORE_DECL
                    + "void f(void) { struct s o; o.h = g; o.h(); }\n"),
            )
        };
        // The stored name, the local and the field each matter.
        assert_eq!(with_define("#define g other\n").sites[0].local_store, None);
        assert_eq!(with_define("#define o other\n").sites[0].local_store, None);
        assert_eq!(with_define("#define h other\n").sites[0].local_store, None);
        // An include is an unknown source of the same.
        assert_eq!(with_define("#include \"x.h\"\n").sites[0].local_store, None);
        // A function-like macro only intercepts the written `field(`.
        assert_eq!(with_define("#define h(x) x\n").sites[0].local_store, None);
        // An unrelated local function-like macro is transparent.
        assert!(
            with_define("#define CALL(x) x\n").sites[0]
                .local_store
                .is_some()
        );
    }

    #[test]
    fn an_object_pointer_root_is_not_an_actual() {
        let facts = collect_src("void f(int *p) { X(p); }\n");
        assert!(facts.macro_calls.is_empty());
    }

    const CB_DECL: &str =
        "typedef void (*Handler)(void);\nvoid nop(void);\nvoid other(void);\n";

    fn collect_cb(body: &str) -> (String, CIndirectFacts) {
        let text = CB_DECL.to_owned() + body;
        let facts = collect_src(&text);
        (text, facts)
    }

    #[test]
    fn parameter_calls_keep_name_position_owner_and_site_byte() {
        let (src, facts) =
            collect_cb("void run(Handler cb, void (*d)(int)) {\ncb(1);\n(*d)(2);\n}\n");
        assert_eq!(facts.callback_sites.len(), 2);
        let first = &facts.callback_sites[0];
        assert_eq!(first.name, "cb");
        assert_eq!(first.position, 0);
        assert_eq!(first.owner_byte as usize, src.find("void run").unwrap());
        assert_eq!(&src[first.site_byte as usize..][..2], "cb");
        assert_eq!(
            &src[facts.callback_sites[1].site_byte as usize..][..4],
            "(*d)"
        );
        assert_eq!(facts.callback_sites[1].name, "d");
        assert_eq!(facts.callback_sites[1].position, 1);
    }

    #[test]
    fn a_function_type_parameter_is_callable_but_an_object_pointer_is_not() {
        let (_, facts) = collect_cb("void run(void cb(int), int *p) { cb(1); p(2); }\n");
        assert_eq!(facts.callback_sites.len(), 1);
        assert_eq!(facts.callback_sites[0].name, "cb");
        assert_eq!(facts.callback_sites[0].position, 0);
    }

    #[test]
    fn a_shadowing_local_takes_the_call_over() {
        let (_, facts) =
            collect_cb("void run(Handler cb) { { Handler cb = nop; cb(1); } }\n");
        assert!(facts.callback_sites.is_empty());
        // An inner block without a shadow is still the parameter.
        let (_, facts) = collect_cb("void run(Handler cb) { { cb(1); } }\n");
        assert_eq!(facts.callback_sites.len(), 1);
    }

    #[test]
    fn reassignment_or_address_escape_only_disqualifies_later_sites() {
        let sites = |body: &str| collect_cb(body).1.callback_sites.len();
        assert_eq!(
            sites("void run(Handler cb) { cb(1); cb = other; cb(2); }\n"),
            1
        );
        assert_eq!(sites("void run(Handler cb) { cb = other; cb(1); }\n"), 0);
        assert_eq!(
            sites("void run(Handler cb) { cb(1); cb += 0; cb(2); }\n"),
            1
        );
        assert_eq!(
            sites("void run(Handler cb) { cb(1); sink(&cb); cb(2); }\n"),
            1
        );
        assert_eq!(sites("void run(Handler cb) { sink(&cb); cb(1); }\n"), 0);
        assert_eq!(sites("void run(Handler cb) { (cb) = other; cb(1); }\n"), 0);
        assert_eq!(
            sites("void run(Handler cb) { cb(1); sink(&(cb)); cb(2); }\n"),
            1
        );
        // A parenthesised callee is still the formal.
        assert_eq!(sites("void run(Handler cb) { (cb)(1); }\n"), 1);
        // The pointer dereference form is not a reassignment.
        assert_eq!(sites("void run(Handler cb) { (*cb)(); }\n"), 1);
    }

    #[test]
    fn only_evaluated_positions_are_sites() {
        let sites = |body: &str| collect_cb(body).1.callback_sites.len();
        assert_eq!(sites("void run(Handler cb) { int x = cb(1); }\n"), 1);
        assert_eq!(sites("void run(Handler cb) { if (cb(1)) other(); }\n"), 1);
        assert_eq!(sites("void run(Handler cb) { sizeof(cb(1)); }\n"), 0);
        // Inside a macro argument the macro may drop it.
        assert_eq!(
            collect_src("#define D(x) x\nvoid run(Handler cb) { D(cb(1)); }\n")
                .callback_sites
                .len(),
            0
        );
        // A plain call in a file without includes cannot be a macro.
        assert_eq!(sites("void run(Handler cb) { wrap(cb(1)); }\n"), 1);
        // An include could define `wrap`.
        assert_eq!(
            collect_src("#include \"x.h\"\nvoid run(Handler cb) { wrap(cb(1)); }\n")
                .callback_sites
                .len(),
            0
        );
    }

    #[test]
    fn a_same_file_macro_of_the_formal_intercepts_the_call() {
        let facts =
            collect_src("#define cb(x) other(x)\nvoid run(Handler cb) { cb(1); }\n");
        assert!(facts.callback_sites.is_empty());
    }

    #[test]
    fn supplied_bare_functions_keep_written_callee_and_call_byte() {
        let (src, facts) = collect_cb(
            "void reg(Handler cb);\nvoid use(void) { reg(nop); reg(&other); }\n",
        );
        assert_eq!(facts.callback_args.len(), 2);
        let first = &facts.callback_args[0];
        assert_eq!(first.callee, "reg");
        assert_eq!(first.position, 0);
        assert_eq!(first.value, "nop");
        assert!(!first.from_macro);
        assert_eq!(&src[first.site_byte as usize..][..3], "reg");
        assert_eq!(facts.callback_args[1].value, "other");
    }

    #[test]
    fn non_bare_and_shadowed_actuals_are_skipped() {
        let values = |body: &str| {
            collect_cb(body)
                .1
                .callback_args
                .iter()
                .map(|a| a.value.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(values("void use(void) { reg(0, nop); }\n"), ["nop"]);
        // A call before the value may itself expand to commas.
        assert!(values("void use(void) { reg(get(), nop); }\n").is_empty());
        assert!(values("void use(void) { void (*nop)(void); reg(nop); }\n").is_empty());
        assert!(values("void use(void) { reg(s.field, &s.field); }\n").is_empty());
        // A parameter (by value or address) is not the file function.
        assert_eq!(
            values("void use(Handler nop) { reg(other, nop); }\n"),
            ["other"]
        );
        assert_eq!(
            values("void use(Handler draw) { reg(other, &draw); }\n"),
            ["other"]
        );
    }

    #[test]
    fn owner_byte_follows_the_c_plugin_definition_start() {
        // A macro invocation the grammar reads as the return type starts
        // the definition at the real header, not at the invocation.
        let text = "LIST(DECL)\nint g(Handler cb) { cb(1); }\n";
        let facts = collect_src(text);
        assert_eq!(facts.callback_sites.len(), 1);
        assert_eq!(
            facts.callback_sites[0].owner_byte as usize,
            text.find("int g").unwrap()
        );
    }

    #[test]
    fn an_earlier_actual_that_can_expand_to_a_comma_shifts_later_positions() {
        let text = "#define PAIR 0, a\nvoid b(void);\nvoid use(void) { supply(PAIR, b); supply((PAIR), b); supply(1, b); supply(x, b); }\n";
        let facts = collect_src(text);
        let vals: Vec<_> = facts
            .callback_args
            .iter()
            .map(|a| (a.position, a.value.as_str()))
            .collect();
        // `PAIR` expands to `0, a`: the written `b` is argument 3 after
        // preprocessing, and nothing is recorded for that call. The
        // parenthesised and literal first arguments keep it at 1, and so
        // does a bare `x` with no include and no object-like define.
        assert_eq!(vals, [(1, "b"), (1, "b"), (0, "x"), (1, "b")]);
    }

    #[test]
    fn a_function_like_macro_named_without_parens_does_not_shift_positions() {
        let facts = collect_src(
            "#define FN(v) v\nvoid b(void);\nvoid use(void) { supply(FN, b); }\n",
        );
        let vals: Vec<_> = facts
            .callback_args
            .iter()
            .map(|a| (a.position, a.value.as_str()))
            .collect();
        assert_eq!(vals, [(0, "FN"), (1, "b")]);
        // An include can define it object-like, so `b` is not proven there
        // (the bare `FN` keeps its own position 0 either way).
        let facts = collect_src(
            "#include \"x.h\"\nvoid b(void);\nvoid use(void) { supply(FN, b); }\n",
        );
        let vals: Vec<_> = facts
            .callback_args
            .iter()
            .map(|a| (a.position, a.value.as_str()))
            .collect();
        assert_eq!(vals, [(0, "FN")]);
    }

    #[test]
    fn a_misparsed_invocation_also_stops_at_an_unstable_argument() {
        let text = "#define PAIR 0, a\nvoid use(void) { RUN_TEST(PAIR, B); }\n";
        let facts = collect_src(text);
        let vals: Vec<_> = facts
            .callback_args
            .iter()
            .map(|a| (a.position, a.value.as_str()))
            .collect();
        // PAIR is object-like; `B`'s written slot moved to 2.
        assert!(vals.is_empty());
        let facts = collect_src("void use(void) { RUN_TEST(PAIR, B); }\n");
        let vals: Vec<_> = facts
            .callback_args
            .iter()
            .map(|a| (a.position, a.value.as_str()))
            .collect();
        assert_eq!(vals, [(0, "PAIR"), (1, "B")]);
    }

    #[test]
    fn a_macro_that_may_write_a_formal_disqualifies_later_sites() {
        let sites = |prefix: &str, body: &str| {
            collect_src(&(prefix.to_owned() + body))
                .callback_sites
                .len()
        };
        let reset = "#define RESET(x) x = other;\n";
        assert_eq!(
            sites(reset, "void u(Handler cb) { RESET(cb); cb(1); }\n"),
            0
        );
        assert_eq!(
            sites(reset, "void u(Handler cb) { cb(1); RESET(cb); cb(2); }\n"),
            1
        );
        // The argument is uppercase here, so the invocation parses as a
        // declaration; it still taints the formal it is handed.
        assert_eq!(
            sites(reset, "void u(Handler CB) { RESET(CB); CB(1); }\n"),
            0
        );
        // Any earlier include could define the callee as a macro.
        assert_eq!(
            sites(
                "#include \"x.h\"\n",
                "void u(Handler cb) { reg(cb); cb(1); }\n"
            ),
            0
        );
        // Without an include a plain name is a function call.
        assert_eq!(sites("", "void u(Handler cb) { reg(cb); cb(1); }\n"), 1);
    }

    #[test]
    fn a_macro_invocation_read_as_a_prototype_still_supplies_bare_arguments() {
        let (src, facts) = collect_cb("void use(void) { RUN_TEST(HANDLER); }\n");
        assert_eq!(facts.callback_args.len(), 1);
        let arg = &facts.callback_args[0];
        assert_eq!(arg.callee, "RUN_TEST");
        assert_eq!(arg.value, "HANDLER");
        assert_eq!(arg.position, 0);
        assert_eq!(&src[arg.site_byte as usize..][..8], "RUN_TEST");
        // A real block-scope prototype is not one.
        let (_, facts) = collect_cb("void use(void) { void helper(int); }\n");
        assert!(facts.callback_args.is_empty());
    }

    #[test]
    fn a_supplying_call_in_an_unevaluated_or_macro_argument_position_is_skipped() {
        let (_, facts) =
            collect_cb("void reg(Handler cb);\nvoid use(void) { sizeof(reg(nop)); }\n");
        assert!(facts.callback_args.is_empty());
        let facts = collect_src(
            "#define D(x) other(x)\nvoid reg(Handler cb);\nvoid use(void) { D(reg(nop)); }\n",
        );
        assert!(facts.callback_args.is_empty());
    }
}
