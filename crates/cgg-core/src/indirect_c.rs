//! C facts for the opt-in field-store pass (`--indirect-calls`).
//!
//! A call written through a struct field — `parser->m_processor(…)` — runs
//! whatever function the code last stored there: `parser->m_processor =
//! contentProcessor`. Nothing in cgg links the two today, so the call stays
//! unresolved.
//!
//! The extraction is deliberately declarative: it records the aggregate
//! declarations and typedef aliases a receiver can name, the store sites
//! whose right-hand side is a bare function name, and the call sites written
//! through `x.f` / `p->f`. The resolver (`cgg_resolve::indirect_c`) ties a
//! site's receiver to an exact aggregate declaration reachable from the
//! file's own `#include` chain, then binds the declared field's stores.
//!
//! The same pass carries the callback half: a call written through a
//! function parameter (`cb(…)`) and the bare functions a caller passed at
//! that parameter's position (`walk(&c, visitor)`). The resolver joins the
//! supplying call's own direct edge, or a proven macro-forwarded call, to
//! the site, so neither half is a bare-name match.
//!
//! Facts are keyed by declaration, not by bare name: a type resolves to the
//! `(file, declaration byte)` aggregate it names, so two `struct Node`
//! declarations in unrelated headers never merge.
//!
//! Held behind [`crate::facts::FileFacts::c_indirect`], set only when the
//! run asked for it; an ordinary run records nothing.

use std::collections::HashMap;

/// A C type written at a declaration, reduced to what resolution needs:
/// the base the declaration names and the pointer depth the declarator
/// adds. `Other` is a base no aggregate can stand for (`int`, `void`, a
/// struct with no body and no name).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum CTypeBase {
    /// A primitive or otherwise uninteresting base type.
    #[default]
    Other,
    /// `struct Name` / `union Name` written directly.
    Tag {
        /// `true` for `union`, `false` for `struct`.
        union: bool,
        name: String,
    },
    /// A typedef name to follow.
    Alias(String),
    /// An anonymous `struct { … }` declared at this byte in the same file
    /// (only reachable through the typedef that names it).
    Anon(u32),
}

/// A base type plus the `*`s its declarator wrote. `XML_Parser` written as
/// a receiver is `Alias("XML_Parser")` with `stars == 0`; the pointer the
/// typedef carries is added when the alias is followed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct CTypeRef {
    pub base: CTypeBase,
    pub stars: u8,
}

impl CTypeRef {
    /// The same base with its pointer depth raised, saturating.
    pub fn pointed(&self) -> Self {
        Self {
            base: self.base.clone(),
            stars: self.stars.saturating_add(1),
        }
    }
}

/// One member of an aggregate declaration.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CMember {
    pub name: String,
    pub ty: CTypeRef,
    /// The member is declared directly as a pointer to a function
    /// (`int (*handler)(void)`). A plain object pointer and a function
    /// returning a pointer are not one; a callable typedef name is left
    /// to the resolver's alias following.
    pub function_pointer: bool,
    /// The member's declarator starts here; two declarations of the same
    /// tag are compared by it.
    pub decl_byte: u32,
}

/// A `struct`/`union` declaration.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CAggregate {
    /// `true` for `union`, `false` for `struct`.
    pub union: bool,
    /// The tag, empty for an anonymous aggregate.
    pub tag: String,
    /// The typedef name an anonymous aggregate is reached by.
    pub alias: String,
    pub decl_byte: u32,
    /// Empty for a forward declaration (`struct X;`).
    pub members: Vec<CMember>,
}

impl CAggregate {
    pub fn member(&self, name: &str) -> Option<&CMember> {
        self.members.iter().find(|m| m.name == name)
    }
}

/// A `typedef`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CTypedef {
    pub name: String,
    /// What the name stands for.
    pub target: CTypeRef,
    /// The target is a function type (`typedef void (*Handler)(void *)`).
    pub callable: bool,
    pub decl_byte: u32,
}

/// A call written through a field: `p->field(...)`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CFieldSite {
    pub field: String,
    /// The receiver's declared type.
    pub recv: CTypeRef,
    /// Written with `->` rather than `.`.
    pub arrow: bool,
    /// The invocation names `macro_name` whose body makes this call on
    /// one of its formals, so `field` and `arrow` are the body's, while
    /// `recv` and `projection` come from the invocation argument bound
    /// to that formal. `None` for an ordinary written call.
    pub macro_name: Option<String>,
    /// One member between the root receiver and `field`, with `true` for
    /// `->`. The root's type is always `recv`.
    pub projection: Option<(String, bool)>,
    /// The invocation argues on the address: of the projected member when
    /// `projection` is set, otherwise of the root.
    pub address_of: bool,
    /// The immediately preceding definite store's `site_byte` in the same
    /// file, when extraction proved one on the same local; `None` otherwise.
    pub local_store: Option<u32>,
    pub site_byte: u32,
    pub site_line: u32,
}

/// One typed invocation argument, at its formal position.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CMacroActual {
    /// Zero-based formal position among the invocation's arguments.
    pub position: u32,
    /// The lexical root receiver's declared type.
    pub recv: CTypeRef,
    pub projection: Option<(String, bool)>,
    pub address_of: bool,
    /// The same as [`CFieldSite::local_store`], before the expander
    /// compares the final member: a candidate store byte, not yet a match.
    pub local_store: Option<u32>,
}

/// A call that might name a macro, with the typed arguments a body formal
/// could make a field call on. Extraction records it before the macro is
/// resolved (the definition may live in another file); the macro pass
/// turns a matching formal-to-member call into a [`CFieldSite`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CMacroCall {
    /// The invocation callee name.
    pub macro_name: String,
    /// The invocation call site, which is also the site of the macro
    /// invocation edge the resolver requires.
    pub site_byte: u32,
    pub site_line: u32,
    /// Only positions whose argument names a typed receiver.
    pub actuals: Vec<CMacroActual>,
}

/// A call written through a parameter of the enclosing function:
/// `cb(…)` / `(*cb)(…)`. `cb` is a formal the resolver can bind to a
/// function a caller passed at that position.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CCallbackSite {
    /// The formal parameter's name (`cb` in either callee form).
    pub name: String,
    /// Zero-based parameter position the formal occupies.
    pub position: u32,
    /// The start byte the enclosing definition's record carries (the real
    /// header, past any macro the grammar folded in front of it), so the
    /// resolver finds the exact function without rescanning spans.
    pub owner_byte: u32,
    pub site_byte: u32,
    pub site_line: u32,
}

/// One bare function designator passed at a callback parameter position:
/// `walk(&c, visitor)`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CCallbackArg {
    /// The supplying call's callee exactly as written.
    pub callee: String,
    /// Zero-based argument position.
    pub position: u32,
    /// The bare function name (`&f` keeps `f`).
    pub value: String,
    /// The supplying call's byte; the direct call edge of `callee` sits
    /// at this same byte.
    pub site_byte: u32,
    /// The supplying call is written in a macro body, so the resolver
    /// must go through the macro's own body edge, not a direct edge here.
    pub from_macro: bool,
}

/// A named function stored into a field: `p->field = f` / `p.field = &f`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CFieldStore {
    pub field: String,
    /// The receiver's declared type.
    pub recv: CTypeRef,
    pub arrow: bool,
    /// The bare function name on the right-hand side.
    pub value: String,
    pub site_byte: u32,
    pub site_line: u32,
    /// A local of `value`'s name is in scope at the store, so the bare
    /// name may not be the file-scope function.
    pub shadowed: bool,
}

/// Every fact the C field-store pass keeps per file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CIndirectFacts {
    pub typedefs: Vec<CTypedef>,
    pub aggregates: Vec<CAggregate>,
    pub sites: Vec<CFieldSite>,
    /// Calls whose arguments a not-yet-resolved macro body may consume.
    pub macro_calls: Vec<CMacroCall>,
    /// Calls written through a parameter of the enclosing function.
    pub callback_sites: Vec<CCallbackSite>,
    /// Bare functions passed at a supplying call's argument position.
    pub callback_args: Vec<CCallbackArg>,
    /// Source order, for lookup by a local-store witness.
    pub stores: Vec<CFieldStore>,
    /// Aggregate declarations by `(declaring byte)`, for anonymous types
    /// a member or a typedef names by position.
    pub anon: HashMap<u32, usize>,
}

impl CIndirectFacts {
    pub fn store_at(&self, byte: u32) -> Option<&CFieldStore> {
        let i = self
            .stores
            .binary_search_by_key(&byte, |s| s.site_byte)
            .ok()?;
        Some(&self.stores[i])
    }

    /// Nothing worth sending to the resolver. A header can carry only
    /// typedefs and aggregates, so those count too.
    pub fn is_empty(&self) -> bool {
        self.sites.is_empty()
            && self.macro_calls.is_empty()
            && self.callback_sites.is_empty()
            && self.callback_args.is_empty()
            && self.stores.is_empty()
            && self.typedefs.is_empty()
            && self.aggregates.is_empty()
    }
}
