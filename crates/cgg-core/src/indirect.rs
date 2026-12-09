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
