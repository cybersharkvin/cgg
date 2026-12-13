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

use crate::facts::TemplateGate;

/// An explicitly written, nonnegative C integer constant that fits a slot
/// index. Never reinterpret a leading-zero (octal) index as decimal.
pub fn slot_index(text: &str) -> Option<u32> {
    let text = text.trim();
    let number = text.trim_end_matches(['u', 'U', 'l', 'L']);
    let suffix = &text[number.len()..];
    if !["", "u", "l", "ul", "lu", "ll", "ull", "llu"]
        .iter()
        .any(|s| suffix.eq_ignore_ascii_case(s))
    {
        return None;
    }
    let (digits, radix) = match number.as_bytes() {
        [b'0', b'x' | b'X', ..] => (&number[2..], 16),
        [b'0', b'b' | b'B', ..] => (&number[2..], 2),
        [b'0', ..] => (number, 8),
        [b'1'..=b'9', ..] => (number, 10),
        _ => return None,
    };
    digits
        .as_bytes()
        .first()?
        .is_ascii_hexdigit()
        .then_some(())?;
    u32::from_str_radix(digits, radix).ok()
}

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
    /// The member is an array (`SCANNER scanners[XML_N_STATES]`); a call
    /// through it carries an element index.
    pub array: bool,
    /// One entry per declared array dimension, the literal bound when the
    /// declarator wrote one. Empty when `array` is false.
    pub dims: Vec<Option<u32>>,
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
    /// Declared array dimensions of the target, one per `[…]`.
    pub dims: Vec<Option<u32>>,
    pub decl_byte: u32,
}

/// A call written through a field: `p->field(...)`, or through one slot of
/// a function-pointer table: `p->scanners[0](...)`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CFieldSite {
    pub field: String,
    /// The receiver's declared type.
    pub recv: CTypeRef,
    /// Written with `->` rather than `.`.
    pub arrow: bool,
    /// The call indexes an array member (whether or not its index is
    /// constant).
    pub array: bool,
    /// The constant element index of an array member call; `None` for a
    /// scalar member and for an array index that is not a constant.
    pub index: Option<u32>,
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

/// A macro field call in an included C body. The include position selects
/// the caller instance; the macro definition is proved at that position.
/// Paths are stored because `FileFacts.file` is still a placeholder while
/// macros expand, before file ids are fixed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CIncludedFieldSite {
    pub template: std::path::PathBuf,
    pub include_byte: u32,
    pub owner_byte: u32,
    pub macro_file: std::path::PathBuf,
    pub macro_byte: u32,
    pub site: CFieldSite,
}

/// One brace initializer of a file-scope object, with its declared type.
/// Extraction records the item tree as written, macro invocations kept
/// unexpanded; `c_macro` splices supported replacements in place.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CInitDecl {
    /// The initialized object's name, for a receiver origin that names it.
    pub name: String,
    /// Block-scope or anonymous (compound literal), so only its writes are
    /// used, not its table backing.
    pub local: bool,
    /// The initialized object's declared type.
    pub recv: CTypeRef,
    /// Declared array dimensions of the object, one per `[…]`.
    pub dims: Vec<Option<u32>>,
    /// The declaration's first byte.
    pub site_byte: u32,
    pub items: Vec<CInitItem>,
}

/// One item of a brace initializer. Positional items fill the aggregate
/// slots in order; a macro is expanded in place before that order is
/// read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CInitItem {
    /// A bare function designator, `f` or `&f`.
    Name { name: String, byte: u32 },
    /// A function-like macro invocation with its argument text.
    Macro {
        name: String,
        args: String,
        byte: u32,
    },
    /// A nested brace list.
    List(Vec<CInitItem>),
    /// `.field = value`.
    Field {
        name: String,
        byte: u32,
        value: Box<CInitItem>,
    },
    /// `[index] = value`. Only a literal index is kept; a macro index is
    /// expanded by the same pass.
    Index {
        index: CInitIndex,
        byte: u32,
        value: Box<CInitItem>,
    },
    /// Anything else (constants, casts, calls). Never a slot by itself,
    /// but a nested list below it still may hold one.
    Other,
}

/// The index of an `[index]` designator, before expansion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CInitIndex {
    Literal(u32),
    Macro(String),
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
    /// Each argument as written, trimmed, at its position. A table index
    /// formal is often a constant only the invocation knows. Bounded per
    /// argument; longer text is emptied.
    pub args: Vec<String>,
    /// The invocation call site, which is also the site of the macro
    /// invocation edge the resolver requires.
    pub site_byte: u32,
    pub site_line: u32,
    /// Only positions whose argument names a typed receiver.
    pub actuals: Vec<CMacroActual>,
    /// Standalone expression statement in the definite body of this owner.
    /// Other contexts cannot borrow a macro binding from an including file.
    pub included_owner: Option<u32>,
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
    /// The receiver's declared type, at the root identifier.
    pub recv: CTypeRef,
    /// Members between the root and `field` (`e->normal.enc.utf8Convert`),
    /// each with `true` for `->`. Empty for a direct field.
    pub projection: Vec<(String, bool)>,
    /// The operator of the final field.
    pub arrow: bool,
    /// The store writes an array element (whether or not its index is a
    /// constant).
    pub array: bool,
    /// The element index when the store wrote a constant one.
    pub index: Option<u32>,
    /// The bare function name on the right-hand side.
    pub value: String,
    pub site_byte: u32,
    pub site_line: u32,
    /// A local of `value`'s name is in scope at the store, so the bare
    /// name may not be the file-scope function.
    pub shadowed: bool,
}

/// A field write: `p->f = accessor()` is an origin, any other write to the
/// same slot (`p->f = other`, `p->f |= x`) makes the origin inexact. The
/// receiver-origin pass keeps every write so a field it cannot prove is
/// never narrowed. Recorded only with `--c-profile`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CCallStore {
    pub field: String,
    /// The receiver's declared type.
    pub recv: CTypeRef,
    pub arrow: bool,
    /// The bare accessor call the write assigns, `Some` only for a plain
    /// `=` whose right side is `callee(…)`.
    pub callee: Option<String>,
    pub site_byte: u32,
    /// An enclosing arm the profile cannot decide, so the write may not
    /// compile.
    pub uncertain: bool,
}

/// An address of a field that escaped (`&p->f`), so an alias may write it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CFieldEscape {
    pub field: String,
    pub recv: CTypeRef,
    pub arrow: bool,
}

/// A field write, escape or update whose receiver is not a bare identifier
/// (`(*p).f`, `p[i].f`, `make()->f`). `recv` is the receiver type when it
/// could be read, `None` when only the field name is known.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CFieldHazard {
    pub field: String,
    pub recv: Option<CTypeRef>,
}

/// A whole-object write (`p = q`, `*p = …`, `p = (T){…}`, a value
/// initializer): every field of the object may change.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CWholeWrite {
    pub recv: CTypeRef,
}

/// A definition whose whole body returns `&object.member`: the origin a
/// [`CCallStore`]'s callee names. The getter name and the object keep
/// their literal token-paste builder (`NS(name)`, `ns(object)`); the
/// include site that instantiates them supplies the prefix or suffix.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CGetter {
    /// The getter's name, without its builder.
    pub name: String,
    /// `Some(builder)` for `BUILDER(name)`.
    pub name_builder: Option<String>,
    /// The returned object, without its builder.
    pub object: String,
    /// `Some(builder)` for `BUILDER(object)`.
    pub object_builder: Option<String>,
    /// The returned member.
    pub member: String,
    /// The definition's first byte.
    pub site_byte: u32,
    /// The definition or one of its sibling returns sits in an arm the
    /// profile cannot decide.
    pub uncertain: bool,
    /// Every arm enclosing the definition itself provably compiles.
    pub outer_certain: bool,
    /// The definition has `static` storage class (file-local linkage).
    pub file_local: bool,
    /// Enclosing configuration arms; the include site resolves them with
    /// the macros its translation unit defines.
    pub gates: Vec<TemplateGate>,
}

/// A token-paste builder in effect at one `#include` site
/// (`#define NS(x) x##NS` -> prefix `""`, suffix `"NS"`; an identity
/// default is both empty).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CIncludeBuilder {
    pub site_byte: u32,
    pub name: String,
    pub prefix: String,
    pub suffix: String,
    /// The last directive before the site could not be read as a literal
    /// paste, so an earlier builder is not proven.
    pub unknown: bool,
}

/// Every fact the C field-store pass keeps per file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CIndirectFacts {
    pub typedefs: Vec<CTypedef>,
    pub aggregates: Vec<CAggregate>,
    pub sites: Vec<CFieldSite>,
    pub included_sites: Vec<CIncludedFieldSite>,
    /// Calls whose arguments a not-yet-resolved macro body may consume.
    pub macro_calls: Vec<CMacroCall>,
    /// Calls written through a parameter of the enclosing function.
    pub callback_sites: Vec<CCallbackSite>,
    /// Bare functions passed at a supplying call's argument position.
    pub callback_args: Vec<CCallbackArg>,
    /// Source order, for lookup by a local-store witness.
    pub stores: Vec<CFieldStore>,
    /// File-scope brace initializers, before macro expansion.
    pub initializers: Vec<CInitDecl>,
    /// Field stores whose right side is an accessor call.
    pub call_stores: Vec<CCallStore>,
    /// Fields whose address was taken in the file.
    pub escapes: Vec<CFieldEscape>,
    /// Field writes/escapes with a non-bare receiver.
    pub hazards: Vec<CFieldHazard>,
    /// Whole-object writes.
    pub whole_writes: Vec<CWholeWrite>,
    /// Definitions returning `&object.member`.
    pub getters: Vec<CGetter>,
    /// Paste builders in effect at an `#include` site, by site byte.
    pub include_builders: Vec<CIncludeBuilder>,
    /// Include-site byte to `true` when the site provably compiles, `false`
    /// when an enclosing arm is undecided.
    pub include_active: HashMap<u32, bool>,
    /// Macros defined before an include site, by site byte.
    pub include_defined: HashMap<u32, Vec<String>>,
    /// Macros undefined before an include site, by site byte.
    pub include_undefined: HashMap<u32, Vec<String>>,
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
            && self.included_sites.is_empty()
            && self.macro_calls.is_empty()
            && self.callback_sites.is_empty()
            && self.callback_args.is_empty()
            && self.stores.is_empty()
            && self.initializers.is_empty()
            && self.call_stores.is_empty()
            && self.escapes.is_empty()
            && self.hazards.is_empty()
            && self.whole_writes.is_empty()
            && self.getters.is_empty()
            && self.include_builders.is_empty()
            && self.include_active.is_empty()
            && self.include_defined.is_empty()
            && self.include_undefined.is_empty()
            && self.typedefs.is_empty()
            && self.aggregates.is_empty()
    }
}
