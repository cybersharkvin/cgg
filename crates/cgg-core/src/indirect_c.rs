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
    pub site_byte: u32,
    pub site_line: u32,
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
    pub stores: Vec<CFieldStore>,
    /// Aggregate declarations by `(declaring byte)`, for anonymous types
    /// a member or a typedef names by position.
    pub anon: HashMap<u32, usize>,
}

impl CIndirectFacts {
    /// Nothing worth sending to the resolver. A header can carry only
    /// typedefs and aggregates, so those count too.
    pub fn is_empty(&self) -> bool {
        self.sites.is_empty()
            && self.stores.is_empty()
            && self.typedefs.is_empty()
            && self.aggregates.is_empty()
    }
}
