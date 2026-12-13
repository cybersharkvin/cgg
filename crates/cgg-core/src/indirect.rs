//! Source facts used only for opt-in callable-field resolution.

#[derive(Clone, Debug, PartialEq)]
pub struct PythonClassStores {
    pub owner: String,
    pub start_byte: u32,
    pub end_byte: u32,
    pub stores: Vec<PythonStore>,
    pub sites: Vec<PythonSite>,
    /// Class or instance assignments can mask a method of this name.
    pub assigned: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PythonSite {
    pub site_byte: u32,
    pub site_line: u32,
    pub field: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PythonStore {
    Bind { field: String, method: String },
    List { field: String },
    Push { container: String, method: String },
    Pop { field: String, container: String },
    Opaque { field: String },
}

/// Python registry facts, captured only for indirect-call analysis.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PythonRegistryFacts {
    pub classes: Vec<PythonRegistryClass>,
    pub registrations: Vec<PythonRegistration>,
    /// Module bindings that prevent a unique static class or function lookup.
    pub shadowed_names: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PythonRegistryClass {
    pub owner: String,
    pub start_byte: u32,
    pub fields: Vec<PythonRegistryField>,
    pub stores: Vec<PythonRegistryStore>,
    pub sites: Vec<PythonRegistrySite>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PythonRegistryField {
    pub name: String,
    pub kind: PythonRegistryFieldKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PythonRegistryFieldKind {
    Dictionary,
    Other,
}

/// A classmethod writes one explicit argument under a key from another.
#[derive(Clone, Debug, PartialEq)]
pub struct PythonRegistryStore {
    pub method: String,
    pub method_start: u32,
    pub registry: String,
    pub key: String,
    pub callback: String,
    /// The store follows a recognized `cls.f = cls.f.copy()` guard.
    pub copy: bool,
    pub parameters: Vec<PythonRegistryParameter>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PythonRegistryParameter {
    pub name: String,
    pub positional: bool,
    pub keyword: bool,
    pub optional: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PythonRegistration {
    pub class: String,
    pub method: String,
    pub site_byte: u32,
    pub args: Vec<PythonRegistryArgument>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PythonRegistryArgument {
    pub name: Option<String>,
    pub value: Option<String>,
    pub key: Option<PythonRegistryKey>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PythonRegistrySite {
    pub method_start: u32,
    pub site_line: u32,
    pub site_byte: u32,
    pub registry: String,
    /// The written subscript expression; used in unresolved-site diagnostics.
    pub name: String,
    pub key: Option<PythonRegistryKey>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PythonRegistryKey {
    NoneLiteral,
    Text(String),
    Integer(i128),
}
