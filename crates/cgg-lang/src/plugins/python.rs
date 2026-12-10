//! Python plugin.
//!
//! Two-phase AST pass over a `tree-sitter-python` tree:
//!
//! * **Definitions** — `function_definition` (including async),
//!   `class_definition` methods, decorators treated as attribute
//!   annotations, and named lambdas bound via `assignment`
//!   (`foo = lambda x: x+1`).
//! * **References** — every `call` whose function is an identifier or
//!   an `attribute`.
//! * **Imports** — `import_statement` and `import_from_statement`,
//!   flattened with alias support.
//! * **Instance-field types** — `self.x = Foo(...)` and class
//!   annotations (`x: Foo`) become `self.x` LocalTypes on every method
//!   of that class, so the type propagator can rewrite `self.x.m()`.
//!
//! Module name for qualified names is derived from the file stem for
//! Task 4. Task 6 will refine this to the full dotted package path by
//! consulting `__init__.py` chains via stack-graphs.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use cgg_core::indirect::{
    PythonClassStores, PythonRegistration, PythonRegistryArgument, PythonRegistryClass,
    PythonRegistryFacts, PythonRegistryField, PythonRegistryFieldKind, PythonRegistryKey,
    PythonRegistryParameter, PythonRegistrySite, PythonRegistryStore, PythonSite,
    PythonStore,
};
use cgg_core::{
    CallAssign, DefRecord, DefVariant, FieldType, FileFacts, FunctionReturn,
    ImportRecord, LocalType, MemberAlias, RefRecord, ids::FileId,
};
use tree_sitter::{Node, Tree};

use crate::LanguagePlugin;

#[derive(Debug)]
pub struct PythonPlugin;

impl LanguagePlugin for PythonPlugin {
    fn id(&self) -> &'static str {
        "python"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &[".py", ".pyi", ".ipynb"]
    }
    fn shebangs(&self) -> &'static [&'static str] {
        &["python3", "python", "python2", "vpython3", "vpython"]
    }
    fn signals(&self) -> crate::PluginSignals {
        crate::PluginSignals {
            attributes: true,
            dyn_uses: true,
            exports: true,
            impls: true,
            test_defs: true,
            unreachable: true,
            value_refs: true,
            visibility: true,
            ..Default::default()
        }
    }

    fn ts_language(&self) -> tree_sitter::Language {
        tree_sitter_python::LANGUAGE.into()
    }

    fn extract(
        &self,
        ctx: &crate::ExtractCtx<'_>,
        file: FileId,
        path: &Path,
        tree: &Tree,
        source: &[u8],
    ) -> FileFacts {
        let mut facts = FileFacts::new(file, path.to_path_buf(), "python");
        let module = module_name(path);
        // The dotted name other modules import this file by: the module
        // name, which for a package's `__init__.py` is the package
        // itself (its definitions still carry `pkg.__init__.` in their
        // qualified names). The resolver maps an import onto the file
        // through this, rather than matching names across the tree.
        let importable = module
            .strip_suffix(".__init__")
            .unwrap_or(if module == "__init__" { "" } else { &module });
        if !importable.is_empty() {
            facts.packages = vec![importable.to_string()];
        }
        let mut walker = Walker {
            ctx: *ctx,
            source,
            facts: &mut facts,
            scope: vec![module.clone()],
            scope_is_class: vec![false],
            bases: Vec::new(),
            class_field_types: Vec::new(),
            class_field_annotated: Vec::new(),
            function_local_classes: BTreeSet::new(),
            registrar_aliases: std::collections::HashMap::new(),
            receiver: None,
            receiver_fields: Vec::new(),
            registry_classes: Vec::new(),
            registry_final: Vec::new(),
            pending_registry_stores: Vec::new(),
            pending_registry_sites: Vec::new(),
            pending_registry_copies: BTreeSet::new(),
            module_writes: BTreeSet::new(),
        };
        walker.walk(tree.root_node());
        let registry = walker.finish_registry(&module);
        let local_classes = std::mem::take(&mut walker.function_local_classes);
        let mut out = facts;
        out.python_registry = registry;
        out.python_receivers =
            super::python_receivers::extract(tree.root_node(), source, &module);
        // A class defined inside a function whose name is defined more
        // than once in the file names no single type: two tests that each
        // define a local `_CrawlSpider` share an owner name, so typing
        // `spider = _CrawlSpider()` bound one test's call to the other
        // test's class. Those receivers stay untyped, as before. A
        // function-local class with a unique name is typed normally.
        if !local_classes.is_empty() {
            let mut seen: BTreeMap<&str, u32> = BTreeMap::new();
            for c in &out.classes {
                let n = c.class_qn.rsplit('.').next().unwrap_or(&c.class_qn);
                *seen.entry(n).or_default() += 1;
            }
            let ambiguous: BTreeSet<String> = local_classes
                .into_iter()
                .filter(|n| seen.get(n.as_str()).copied().unwrap_or(0) > 1)
                .collect();
            if !ambiguous.is_empty() {
                out.local_types
                    .retain(|t| !ambiguous.contains(&t.type_name));
            }
        }
        if ctx.deadcode_signals {
            out.unreachable =
                super::cfg::unreachable_after_terminator(tree, &super::cfg::PYTHON);
        }
        if ctx.deadcode_signals {
            out.dyn_uses = super::dynuse::extract(tree, source, "python");
        }
        // `__all__` is Python's explicit export list; a name in it is
        // public API even when nothing in the package references it.
        out.exports = py_dunder_all(tree, source);
        retain_scoped_value_refs(&mut out);
        out.project_receiver_calls.sort_unstable();
        out
    }
}

/// Derive a module name from the file path.
///
/// Walks the path's parents looking for directories that contain
/// `__init__.py`; those become module name segments, giving the full
/// dotted path (`pkg.sub.module`). If no package markers are found,
/// falls back to the file stem.
fn module_name(path: &Path) -> String {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("module");
    let mut parts: Vec<String> = vec![stem.to_string()];
    let mut dir = path.parent();
    while let Some(d) = dir {
        let init_py = d.join("__init__.py");
        if init_py.exists()
            && let Some(name) = d.file_name().and_then(|s| s.to_str())
        {
            parts.push(name.to_string());
            dir = d.parent();
            continue;
        }
        break;
    }
    parts.reverse();
    parts.join(".")
}

struct Walker<'a> {
    /// File-level aliases of a registrar (`tool = mcp.tool`), read at the
    /// module node: see `registrar::file_aliases`.
    registrar_aliases: std::collections::HashMap<String, String>,
    source: &'a [u8],
    /// Per-run extraction switches; see `crate::ExtractCtx`.
    ctx: crate::ExtractCtx<'a>,
    facts: &'a mut FileFacts,
    scope: Vec<String>,
    /// Parallel to `scope`: whether each entry is a `class` body. A
    /// `def` is a method only when its *immediate* scope is a class; a
    /// function nested inside a method is a plain function.
    scope_is_class: Vec<bool>,
    /// Base classes of the enclosing `class`, innermost last.
    bases: Vec<Vec<String>>,
    /// Instance-attribute types of the enclosing `class`, innermost last.
    /// `self.controller = Controller(...)` and `controller: Controller`
    /// both land here; a post-pass on the class copies them onto every
    /// method as `self.<field>` LocalTypes so the type propagator can
    /// rewrite `self.controller.open()`.
    class_field_types: Vec<BTreeMap<String, String>>,
    /// Fields of the enclosing `class` whose type came from a class-level
    /// annotation. The declared type wins over any assignment.
    class_field_annotated: Vec<BTreeSet<String>>,
    /// Names of classes defined inside a function body anywhere in the
    /// file. Their names are not unique across the file, so they are
    /// never used as a receiver type.
    function_local_classes: BTreeSet<String>,
    receiver: Option<MethodReceiver<'a>>,
    receiver_fields: Vec<ReceiverFields<'a>>,
    /// One entry per enclosing class while `indirect_calls` is on, for
    /// the opt-in callable-field (registry) pass.
    registry_classes: Vec<PythonRegistryClass>,
    registry_final: Vec<PythonRegistryClass>,
    pending_registry_stores: Vec<PendingRegistryStore>,
    pending_registry_sites: Vec<PendingRegistrySite>,
    pending_registry_copies: BTreeSet<String>,
    /// Module bindings that mask a written class or callback reference.
    module_writes: BTreeSet<String>,
}

struct PendingRegistryStore {
    method: String,
    method_start: u32,
    store_byte: u32,
    registry: String,
    key: String,
    callback: String,
    copy: bool,
}

struct PendingRegistrySite {
    method_start: u32,
    site_line: u32,
    site_byte: u32,
    registry: String,
    name: String,
    key: Option<PythonRegistryKey>,
}

struct MethodReceiver<'a> {
    name: &'a str,
    body_start: usize,
    on_class: bool,
    calls: Vec<usize>,
    delegates: Vec<cgg_core::facts::PythonDelegate>,
    writes: BTreeSet<&'a str>,
    stores: Vec<PythonStore>,
    registry_writes: BTreeSet<&'a str>,
}

#[derive(Default)]
struct ReceiverFields<'a> {
    class: BTreeSet<&'a str>,
    instance: BTreeSet<&'a str>,
    calls: Vec<(usize, bool)>,
    stores: Vec<PythonStore>,
}

impl<'a> Walker<'a> {
    fn text(&self, node: Node) -> &str {
        node.utf8_text(self.source).unwrap_or("")
    }

    fn walk(&mut self, node: Node) {
        if node.kind() == "module" && node.parent().is_none() {
            self.registrar_aliases =
                super::registrar::file_aliases(&self.ctx, node, self.source);
        }
        if self.ctx.reference_sites {
            self.capture_value_positions(node);
        }
        if self.ctx.property_sites {
            self.capture_property_reads(node);
        }
        if node.kind() == "assignment" {
            self.record_receiver_field(node);
        }
        match node.kind() {
            "class_definition" => {
                let name = node
                    .child_by_field_name("name")
                    .map(|n| self.text(n).to_string())
                    .unwrap_or_default();
                // Checked before the push: is any enclosing scope a function?
                if !name.is_empty() && self.scope_is_class.iter().skip(1).any(|c| !c) {
                    self.function_local_classes.insert(name.clone());
                }
                if !name.is_empty() {
                    self.scope.push(name);
                    self.scope_is_class.push(true);
                }
                // `class Encoder(nn.Module)` is the only thing that says
                // the runtime calls `forward`; nothing else in the file
                // does. A base that names no static type becomes
                // `PY_OPAQUE_BASE` in the raw list so the hierarchy pass
                // keeps the list's order and knows where it goes blind;
                // `base_types` stays name-only for every other reader.
                let bases = super::attrs::base_types(node, self.source);
                // Recorded for every class, methods or not, so an
                // inheritance chain can pass through
                // `class Middle(Base): pass`.
                self.facts.classes.push(cgg_core::ClassDecl {
                    class_qn: self.scope.join("."),
                    base_types: bases.clone(),
                    line: node.start_position().row as u32 + 1,
                    // Raw, order-preserving bases are read by the
                    // ordinary receiver screening too, not only by
                    // `--dynamic-dispatch`; `?` keeps an opaque base in
                    // its place so a later base is not promoted.
                    python_bases: class_bases(node, self.source),
                });
                self.bases.push(bases);
                collect_class_fields(node, self.source, &self.scope, self.facts);
                self.class_field_types.push(BTreeMap::new());
                if let Some(fields) = self.class_field_types.last_mut() {
                    scan_class_annotations(node, self.source, fields);
                }
                self.class_field_annotated.push(
                    self.class_field_types
                        .last()
                        .map(|m| m.keys().cloned().collect())
                        .unwrap_or_default(),
                );
                let outer_receiver = self.receiver.take();
                self.receiver_fields.push(ReceiverFields::default());
                if self.ctx.indirect_calls {
                    self.registry_classes.push(PythonRegistryClass {
                        owner: self.scope.join("."),
                        start_byte: node.start_byte() as u32,
                        fields: Vec::new(),
                        stores: Vec::new(),
                        sites: Vec::new(),
                    });
                }
                self.walk_children(node);
                if self.ctx.indirect_calls
                    && let Some(state) = self.registry_classes.pop()
                {
                    if !state.fields.is_empty()
                        || !state.stores.is_empty()
                        || !state.sites.is_empty()
                    {
                        self.registry_final.push(state);
                    }
                }
                self.receiver = outer_receiver;
                if let Some(fields) = self.receiver_fields.pop() {
                    if self.ctx.dynamic_dispatch
                        && (!fields.class.is_empty() || !fields.instance.is_empty())
                    {
                        self.facts
                            .python_dispatch
                            .get_or_insert_with(Default::default)
                            .fields
                            .push(cgg_core::facts::PythonDispatchFields {
                                owner: self.scope.join("."),
                                class: fields
                                    .class
                                    .iter()
                                    .map(|s| (*s).to_owned())
                                    .collect(),
                                instance: fields
                                    .instance
                                    .iter()
                                    .map(|s| (*s).to_owned())
                                    .collect(),
                            });
                    }
                    if !fields.stores.is_empty() {
                        self.facts.python_indirect.push(PythonClassStores {
                            owner: self.scope.join("."),
                            start_byte: node.start_byte() as u32,
                            end_byte: node.end_byte() as u32,
                            stores: fields.stores,
                            sites: fields
                                .calls
                                .iter()
                                .filter_map(|&(i, on_class)| {
                                    let r = &self.facts.references[i];
                                    (!on_class
                                        && fields.instance.contains(r.name.as_str()))
                                    .then(|| PythonSite {
                                        site_byte: r.site_byte,
                                        site_line: r.site_line,
                                        field: r.name.clone(),
                                    })
                                })
                                .collect(),
                            assigned: fields
                                .class
                                .union(&fields.instance)
                                .map(|s| (*s).to_owned())
                                .collect(),
                        });
                    }
                    self.facts.project_receiver_calls.extend(
                        fields.calls.into_iter().filter_map(|(i, on_class)| {
                            let r = &self.facts.references[i];
                            (fields.class.contains(r.name.as_str())
                                || (!on_class
                                    && fields.instance.contains(r.name.as_str())))
                            .then(|| (r.site_byte, r.name.clone()))
                        }),
                    );
                }
                self.emit_instance_field_types();
                self.class_field_types.pop();
                self.class_field_annotated.pop();
                self.bases.pop();
                if node.child_by_field_name("name").is_some() {
                    self.scope.pop();
                    self.scope_is_class.pop();
                }
                return;
            }
            "function_definition" => {
                self.record_function(node);
                let receiver = self.facts.definitions.last().and_then(|d| {
                    if self.scope_is_class.last() != Some(&true)
                        || d.start_byte as usize != node.start_byte()
                        || d.attributes.iter().any(|a| a.contains("staticmethod"))
                    {
                        return None;
                    }
                    first_receiver(
                        node,
                        self.source,
                        d.variant == DefVariant::ClassMethod,
                    )
                });
                let outer_receiver = std::mem::replace(&mut self.receiver, receiver);
                let outer_registry = self.ctx.indirect_calls.then(|| {
                    (
                        std::mem::take(&mut self.pending_registry_stores),
                        std::mem::take(&mut self.pending_registry_sites),
                        std::mem::take(&mut self.pending_registry_copies),
                    )
                });
                // Push the function name to enable nested-function qualified names.
                let name = node
                    .child_by_field_name("name")
                    .map(|n| self.text(n).to_string())
                    .unwrap_or_default();
                if !name.is_empty() {
                    self.scope.push(name.clone());
                    self.scope_is_class.push(false);
                }
                self.walk_children(node);
                if let Some((stores, sites, copies)) = outer_registry {
                    self.commit_registry_method(node);
                    self.pending_registry_stores = stores;
                    self.pending_registry_sites = sites;
                    self.pending_registry_copies = copies;
                }
                if let Some(receiver) = self.receiver.take() {
                    self.finish_receiver(node, receiver);
                }
                self.receiver = outer_receiver;
                if !name.is_empty() {
                    self.scope.pop();
                    self.scope_is_class.pop();
                }
                return;
            }
            "lambda" if self.receiver.is_some() => {
                let receiver = self.receiver.take();
                self.walk_children(node);
                self.receiver = receiver;
                return;
            }
            "expression_statement" => {
                // Named lambdas: `foo = lambda x: x + 1`
                if let Some(rec) = self.named_lambda(node) {
                    self.facts.definitions.push(rec);
                }
                // Constructor inference: `x = Foo(...)`
                self.infer_assignment_type(node);
                self.capture_assignment_refs(node);
                self.walk_children(node);
                return;
            }
            "import_statement" | "import_from_statement" => {
                self.record_import(node);
                return;
            }
            "call" => {
                if self.ctx.indirect_calls {
                    self.record_receiver_push(node);
                    self.record_registration(node);
                    self.record_registry_site(node);
                }
                if self.ctx.dynamic_dispatch {
                    self.record_delegation(node);
                }
                let context = match self.ref_from_call(node) {
                    Some(r) => {
                        // Django's `urls.py` is ordinary Python:
                        // `path("users/", views.list_users)` puts the
                        // handler in argument position, so the callee
                        // alone says nothing.
                        let context = if r.receiver_hint.is_empty() {
                            r.name.clone()
                        } else {
                            format!("{}.{}", r.receiver_hint, r.name)
                        };
                        if r.invocant
                            && let Some(receiver) = &mut self.receiver
                        {
                            receiver.calls.push(self.facts.references.len());
                        }
                        self.facts.references.push(r);
                        let context = self
                            .registrar_aliases
                            .get(&context)
                            .cloned()
                            .unwrap_or(context);
                        let extra = super::registrar::capture(
                            &self.ctx,
                            node,
                            self.source,
                            &context,
                        );
                        self.facts.references.extend(extra);
                        context
                    }
                    // The callee is not a plain name —
                    // `ConfigAttribute[timedelta](...)` is a subscript,
                    // and a call on any other expression lands here too.
                    // Nothing names the *callee*, but the arguments are
                    // still references, and flask's two `_make_timedelta`
                    // definitions were reported dead on exactly this
                    // shape. An empty context matches no registrar verb,
                    // which is the right answer for an unnameable callee.
                    None => String::new(),
                };
                // A callable handed to an *ordinary* call — click's
                // `callback=`, SQLAlchemy's `event.listen`,
                // `staticmethod(...)` — is a real reference that no
                // framework rule covers. Without it the target reads as
                // never-referenced.
                let vals = super::registrar::capture_value_refs(
                    &self.ctx,
                    node,
                    self.source,
                    &context,
                );
                self.facts.references.extend(vals);
                self.walk_children(node);
                return;
            }
            _ => {}
        }
        self.walk_children(node);
    }

    fn walk_children(&mut self, node: Node) {
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                self.walk(cursor.node());
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
    }

    /// Value positions no call encloses, when the run records reference
    /// sites: `return _f`, `yield _f`, a bare decorator `@_deco`, a
    /// default `cb=_f`, a comprehension's value `{k: _f for k in …}`, an
    /// identity test `x is _f`. Each name is recorded the way the call it
    /// would be if invoked is (`_f` bare, `self._m` through `self`),
    /// marked `value_ref` so what it resolves to is a reference edge.
    fn capture_value_positions(&mut self, node: Node) {
        let values: Vec<Node> = match node.kind() {
            "return_statement" | "yield" | "decorator" => {
                let mut c = node.walk();
                node.named_children(&mut c).collect()
            }
            "default_parameter" | "typed_default_parameter" => {
                node.child_by_field_name("value").into_iter().collect()
            }
            "dictionary_comprehension"
            | "list_comprehension"
            | "set_comprehension"
            | "generator_expression" => {
                node.child_by_field_name("body").into_iter().collect()
            }
            "comparison_operator" => {
                let mut c = node.walk();
                let identity = node
                    .children(&mut c)
                    .any(|t| !t.is_named() && matches!(t.kind(), "is" | "is not"));
                if !identity {
                    return;
                }
                let mut c = node.walk();
                node.named_children(&mut c).collect()
            }
            _ => return,
        };
        for v in values {
            self.value_position_ref(v, 0);
        }
    }

    fn value_position_ref(&mut self, v: Node, depth: u8) {
        if depth > 4 {
            return;
        }
        let (name_node, recv) = match v.kind() {
            "identifier" => (v, String::new()),
            "attribute" => {
                let (Some(obj), Some(attr)) = (
                    v.child_by_field_name("object"),
                    v.child_by_field_name("attribute"),
                ) else {
                    return;
                };
                (attr, self.text(obj).to_string())
            }
            "pair" => {
                if let Some(val) = v.child_by_field_name("value") {
                    self.value_position_ref(val, depth + 1);
                }
                return;
            }
            "conditional_expression" => {
                // `a if cond else b`: the condition is not a value.
                let mut c = v.walk();
                let parts: Vec<Node> = v.named_children(&mut c).collect();
                for (i, p) in parts.into_iter().enumerate() {
                    if i != 1 {
                        self.value_position_ref(p, depth + 1);
                    }
                }
                return;
            }
            "tuple"
            | "list"
            | "set"
            | "expression_list"
            | "dictionary"
            | "parenthesized_expression"
            | "boolean_operator" => {
                let mut c = v.walk();
                let parts: Vec<Node> = v.named_children(&mut c).collect();
                for p in parts {
                    self.value_position_ref(p, depth + 1);
                }
                return;
            }
            _ => return,
        };
        let name = self.text(name_node).to_string();
        if name.is_empty() {
            return;
        }
        self.facts.references.push(RefRecord {
            name,
            receiver_hint: recv,
            site_line: (name_node.start_position().row as u32) + 1,
            site_byte: name_node.start_byte() as u32,
            value_ref: true,
            ..Default::default()
        });
    }

    /// Capture callables named on the right-hand side of an assignment.
    ///
    /// `DAEMONIZED_TASKS = {'check_status': _check_status}` and
    /// `__setitem__ = __delitem__ = _fail` are references, but no call
    /// encloses them, so the argument-slot pass never sees them.
    ///
    /// Only literal containers and bare names are followed. A call on
    /// the right (`x = compute()`) is left alone: the walker visits it
    /// on its own turn, and descending here as well would emit the
    /// callee twice.
    fn capture_assignment_refs(&mut self, node: Node) {
        let mut cursor = node.walk();
        let assignments: Vec<Node> = node
            .named_children(&mut cursor)
            .filter(|c| matches!(c.kind(), "assignment" | "augmented_assignment"))
            .collect();

        for a in assignments {
            let Some(rhs) = a.child_by_field_name("right") else {
                continue;
            };
            if !matches!(
                rhs.kind(),
                "dictionary"
                    | "list"
                    | "tuple"
                    | "set"
                    | "identifier"
                    | "attribute"
                    // `a = b = _fail` nests the second assignment on
                    // the right of the first.
                    | "assignment"
                    // `handler = x or _default_request` and
                    // `handler = a if c else b` name a callable without
                    // a call or a literal container.
                    | "boolean_operator"
                    | "conditional_expression"
                    | "parenthesized_expression"
            ) {
                continue;
            }
            let refs =
                super::registrar::capture_value_position(&self.ctx, rhs, self.source, "");
            self.facts.references.extend(refs);
        }
    }

    /// Attribute reads that could run a property getter, when the run
    /// records property sites: a call's arguments and keyword values
    /// (`sample_grid(voxel.feats, device=pipeline.device)`), the
    /// right-hand side of an assignment (`uvs = mesh.uv`), and
    /// `return`/`yield` values. The assignment arm also links a variable
    /// to a call on the right (`voxel = pipeline.decode_tex_slat(…)`)
    /// so the property-edge pass can type it from the callee's declared
    /// return type.
    ///
    /// Only reads a declarative table can type are recorded: the object
    /// is a plain identifier (a parameter or local), or a `self.`/`cls.`
    /// path the class-field annotations already know. A call result
    /// (`make().shape`), a subscript's tail (`rows[i].feats`), or a
    /// chain off neither (`a.f.g`) has no declared type to read — the
    /// pass would drop them anyway, so they are never captured.
    fn capture_property_reads(&mut self, node: Node) {
        let reads: Vec<Node> = match node.kind() {
            "call" => {
                let Some(args) = node.child_by_field_name("arguments") else {
                    return;
                };
                let mut c = args.walk();
                args.named_children(&mut c)
                    .flat_map(|a| match a.kind() {
                        "keyword_argument" => a
                            .child_by_field_name("value")
                            .into_iter()
                            .collect::<Vec<_>>(),
                        _ => vec![a],
                    })
                    .collect()
            }
            "assignment" => {
                if let (Some(left), Some(right)) = (
                    node.child_by_field_name("left"),
                    node.child_by_field_name("right"),
                ) && left.kind() == "identifier"
                    && right.kind() == "call"
                {
                    let var_name = self.text(left).to_string();
                    if !var_name.is_empty() {
                        self.facts.call_assignments.push(CallAssign {
                            var_name,
                            site_line: right.start_position().row as u32 + 1,
                        });
                    }
                }
                node.child_by_field_name("right").into_iter().collect()
            }
            "return_statement" | "yield" => {
                let mut c = node.walk();
                node.named_children(&mut c).collect()
            }
            _ => return,
        };
        for v in reads {
            self.property_read_ref(v, 0);
        }
    }

    /// One candidate read: an `attribute` on a typeable object, or a
    /// container to descend into. A call is *not* descended into — its
    /// own arguments are captured when the walk reaches that node.
    fn property_read_ref(&mut self, v: Node, depth: u8) {
        if depth > 3 {
            return;
        }
        match v.kind() {
            "attribute" => {
                let (Some(obj), Some(attr)) = (
                    v.child_by_field_name("object"),
                    v.child_by_field_name("attribute"),
                ) else {
                    return;
                };
                let obj_text = self.text(obj);
                let typeable = obj.kind() == "identifier"
                    || obj_text.starts_with("self.")
                    || obj_text.starts_with("cls.");
                if !typeable {
                    return;
                }
                let name = self.text(attr);
                if name.is_empty() {
                    return;
                }
                self.facts.references.push(RefRecord {
                    name: name.to_string(),
                    receiver_hint: obj_text.to_string(),
                    site_line: (attr.start_position().row as u32) + 1,
                    site_byte: attr.start_byte() as u32,
                    property_read: true,
                    ..Default::default()
                });
            }
            // `voxel.shape[1]`: the subscript does not change what
            // is read — the getter runs either way. The grammar names the
            // subscripted expression `value` (attributes use `object`).
            "subscript" => {
                let obj = v
                    .child_by_field_name("value")
                    .or_else(|| v.child_by_field_name("object"));
                if let Some(obj) = obj {
                    self.property_read_ref(obj, depth + 1);
                }
            }
            "tuple"
            | "list"
            | "set"
            | "parenthesized_expression"
            | "boolean_operator"
            | "list_splat"
            | "dictionary_splat" => {
                let mut c = v.walk();
                let parts: Vec<Node> = v.named_children(&mut c).collect();
                for p in parts {
                    self.property_read_ref(p, depth + 1);
                }
            }
            "pair" => {
                if let Some(val) = v.child_by_field_name("value") {
                    self.property_read_ref(val, depth + 1);
                }
            }
            "conditional_expression" => {
                // `a.f if cond else b.g`: the condition is not a value.
                let mut c = v.walk();
                let parts: Vec<Node> = v.named_children(&mut c).collect();
                for (i, p) in parts.into_iter().enumerate() {
                    if i != 1 {
                        self.property_read_ref(p, depth + 1);
                    }
                }
            }
            _ => {}
        }
    }

    /// Typed parameters and a declared return type, for the property-edge
    /// pass only (`--property-edges`): `pipeline: ImagePipeline`
    /// types the receiver `pipeline` of every read in this def;
    /// `-> SparseTensor` types whatever a call to this def is assigned
    /// to. Deliberately not in `local_types` — the type propagator reads
    /// that table for every call in the file, and these tables must not
    /// move an edge an ordinary run resolves its own way.
    fn record_declarative_types(&mut self, node: Node, qn: &str) {
        if let Some(params) = node.child_by_field_name("parameters") {
            let mut c = params.walk();
            for p in params.named_children(&mut c) {
                let (name_node, type_node) = match p.kind() {
                    "typed_parameter" | "typed_default_parameter" => {
                        // `typed_default_parameter` names its field
                        // `name`; a bare `typed_parameter` (`a: Foo`)
                        // does not — the name is its first identifier.
                        let name = p.child_by_field_name("name").or_else(|| {
                            let mut c = p.walk();
                            p.named_children(&mut c).find(|n| n.kind() == "identifier")
                        });
                        (name, p.child_by_field_name("type"))
                    }
                    _ => continue,
                };
                let (Some(name_node), Some(type_node)) = (name_node, type_node) else {
                    continue;
                };
                // `self`/`cls` are typed by their class, never by an
                // annotation someone hung on them.
                let var = self.text(name_node);
                if var.is_empty() || var == "self" || var == "cls" {
                    continue;
                }
                let Some(type_name) = annotation_type_stem(self.text(type_node)) else {
                    continue;
                };
                self.facts.param_types.push(LocalType {
                    var_name: var.to_string(),
                    type_name,
                    scope_byte: node.start_byte() as u32,
                    type_module: String::new(),
                });
            }
        }
        if let Some(ret) = node.child_by_field_name("return_type")
            && let Some(type_name) = annotation_type_stem(self.text(ret))
        {
            self.facts.function_returns.push(FunctionReturn {
                def_qn: qn.to_string(),
                type_name,
            });
        }
    }

    fn record_function(&mut self, node: Node) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let simple = self.text(name_node).to_string();
        if simple.is_empty() {
            return;
        }

        let is_async = node.children(&mut node.walk()).any(|c| c.kind() == "async");

        let decorators = collect_decorators(node, self.source);

        // Classify variant:
        //   * inside `class_definition`: method.
        //   * decorator @staticmethod / @classmethod / @property refine it.
        //   * `__init__` -> Constructor; `__del__` -> Destructor.
        // The immediate scope decides. Asking whether *any* enclosing
        // scope is a class made `def _scan()` nested inside a method a
        // method too, and a bare `_scan()` call then never bound to it.
        let inside_class = self.scope_is_class.last().copied().unwrap_or(false);
        let variant = if simple == "__init__" && inside_class {
            DefVariant::Constructor
        } else if simple == "__del__" && inside_class {
            DefVariant::Destructor
        } else if decorators.iter().any(|d| d.contains("staticmethod")) {
            DefVariant::StaticMethod
        } else if decorators.iter().any(|d| d.contains("classmethod")) {
            DefVariant::ClassMethod
        } else if decorators.iter().any(|d| d.contains("property")) {
            DefVariant::Property
        } else if is_async {
            DefVariant::AsyncFunction
        } else if inside_class {
            DefVariant::InherentMethod
        } else {
            DefVariant::FreeFunction
        };

        let qn = qualified_name(&self.scope, &simple);
        let (sl, el) = line_range(node);
        let simple_for_vis = simple.clone();

        if self.ctx.property_sites {
            self.record_declarative_types(node, &qn);
        }

        self.facts.definitions.push(DefRecord {
            simple_name: simple,
            qualified_name: qn,
            variant,
            start_line: sl,
            end_line: el,
            start_byte: node.start_byte() as u32,
            end_byte: node.end_byte() as u32,
            signature_hint: super::extract_signature(self.text(node)),
            visibility: String::new(),
            vis: py_vis(&simple_for_vis),
            test_role: py_test_role(&simple_for_vis, &decorators),
            attributes: decorators,
            base_types: self.bases.last().cloned().unwrap_or_default(),
            ..Default::default()
        });
    }

    fn infer_assignment_type(&mut self, node: Node) {
        // `x = Foo(...)` where Foo starts with uppercase -> x has type Foo
        let assign = node.named_child(0);
        let Some(assign) = assign else { return };
        if assign.kind() != "assignment" {
            return;
        }
        // `self.x: Optional[Foo] = None` in a method declares the field's
        // type as a class-level `x: Foo` does, and wins over assignments
        // the same way.
        if self.record_annotated_self_field(assign) {
            return;
        }
        let left = assign.child_by_field_name("left");
        let right = assign.child_by_field_name("right");
        let (Some(left), Some(right)) = (left, right) else {
            return;
        };
        // `x = a.b.c` — the local is another name for the member read;
        // a bare call through it is that member's call (fork.5). The
        // same-named read (`x = obj.x`) is no alias: the locals walk
        // records no binding for it, so a bare `x()` still names `x`,
        // and none is recorded here either. The decl byte is the
        // statement's — the byte the locals walk reads as the binding's
        // declaration (`scope::FileLocals` matches the two).
        if right.kind() == "attribute" && left.kind() == "identifier" {
            if let (Some(obj), Some(attr)) = (
                right.child_by_field_name("object"),
                right.child_by_field_name("attribute"),
            ) {
                let name = self.text(left).to_string();
                let member = self.text(attr).to_string();
                let head = self.text(obj).to_string();
                if !name.is_empty()
                    && !member.is_empty()
                    && name != member
                    && !head.is_empty()
                {
                    self.facts.member_aliases.push(MemberAlias {
                        name,
                        head,
                        member,
                        decl_byte: node.start_byte() as u32,
                    });
                }
            }
            return;
        }
        if right.kind() != "call" {
            return;
        }
        let func = right.child_by_field_name("function");
        let Some(func) = func else { return };
        let Some(type_name) = constructor_type(func, self.source) else {
            return;
        };

        if left.kind() == "identifier" {
            let var_name = self.text(left).to_string();
            if var_name.is_empty() {
                return;
            }
            if func.kind() == "attribute"
                && !self.facts.module_typed_locals.contains(&var_name)
            {
                self.facts.module_typed_locals.push(var_name.clone());
            }
            let type_module = constructor_module(self, func).unwrap_or_default();
            self.facts.local_types.push(LocalType {
                var_name,
                type_name,
                scope_byte: node.start_byte() as u32,
                type_module,
            });
            return;
        }

        // `self.controller = Controller(...)` — instance field. Recorded
        // on the enclosing class and copied onto every method at class
        // exit; the assignment site itself is not a useful scope.
        if left.kind() == "attribute" {
            let Some(obj) = left.child_by_field_name("object") else {
                return;
            };
            let Some(attr) = left.child_by_field_name("attribute") else {
                return;
            };
            if self.text(obj) != "self" {
                return;
            }
            let field = self.text(attr).to_string();
            if field.is_empty() {
                return;
            }
            // A field assigned two different types (`self.game = Game()`
            // here, `self.game = BaseGame()` there) has no single type.
            // Last-write-wins sent every call to whichever assignment
            // came last, so it is left untyped instead (an empty name,
            // skipped at emit). A class-level annotation is the declared
            // type and is never overridden.
            let annotated = self
                .class_field_annotated
                .last()
                .is_some_and(|a| a.contains(&field));
            if let Some(fields) = self.class_field_types.last_mut()
                && !annotated
            {
                match fields.get(&field) {
                    None => {
                        fields.insert(field, type_name);
                    }
                    Some(t) if *t == type_name => {}
                    Some(_) => {
                        fields.insert(field, String::new());
                    }
                }
            }
        }
    }

    /// `self.<field>: <annotation> [= …]` inside a method: record the
    /// annotated type as the field's declared type. `true` when the
    /// statement was such an annotation (typed or not).
    fn record_annotated_self_field(&mut self, assign: Node) -> bool {
        let Some(ty) = assign.child_by_field_name("type") else {
            return false;
        };
        let Some(left) = assign.child_by_field_name("left") else {
            return false;
        };
        if left.kind() != "attribute" {
            return false;
        }
        let (Some(obj), Some(attr)) = (
            left.child_by_field_name("object"),
            left.child_by_field_name("attribute"),
        ) else {
            return false;
        };
        if self.text(obj) != "self" {
            return false;
        }
        let field = self.text(attr).to_string();
        let Some(stem) = annotation_type_stem(self.text(ty)) else {
            return true;
        };
        if field.is_empty() {
            return true;
        }
        let class_level = self
            .class_field_annotated
            .last()
            .is_some_and(|a| a.contains(&field));
        if !class_level && let Some(fields) = self.class_field_types.last_mut() {
            fields.insert(field.clone(), stem);
            if let Some(a) = self.class_field_annotated.last_mut() {
                a.insert(field);
            }
        }
        true
    }

    /// Copy the enclosing class's instance-field types onto every method
    /// of that class, keyed by the method's start byte so `self.x.m()`
    /// inside `connect` sees a type assigned in `__init__`.
    fn emit_instance_field_types(&mut self) {
        let Some(fields) = self.class_field_types.last() else {
            return;
        };
        if fields.is_empty() {
            return;
        }
        // Full class QN (`mod.Other.App`), not the bare last segment —
        // a nested `class App` must not inherit (or donate) field types
        // from a module-level `class App` in the same file.
        let class_qn = self.scope.join(".");
        if class_qn.is_empty() {
            return;
        }
        let fields: Vec<(String, String)> = fields
            .iter()
            .filter(|(_, v)| !v.is_empty())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        // The same declarations into the run-wide field table (fork.5):
        // the type propagator's member-chain reading types `window._download`
        // in ANOTHER file through it — the per-method `self._download`
        // local types below stay in this file. The owner is the bare
        // class name, matching the owner segment of a method.
        let owner = class_qn.rsplit('.').next().unwrap_or("").to_string();
        if !owner.is_empty() {
            for (fname, ty) in &fields {
                self.facts.field_types.push(FieldType {
                    owner: owner.clone(),
                    field: fname.clone(),
                    type_name: ty.clone(),
                });
            }
        }
        let starts: Vec<u32> = self
            .facts
            .definitions
            .iter()
            .filter(|d| {
                d.qualified_name
                    .rsplit_once('.')
                    .is_some_and(|(owner, _)| owner == class_qn)
            })
            .map(|d| d.start_byte)
            .collect();
        for start in starts {
            for (fname, ty) in &fields {
                self.facts.local_types.push(LocalType {
                    var_name: format!("self.{fname}"),
                    type_name: ty.clone(),
                    scope_byte: start,
                    type_module: String::new(),
                });
            }
        }
    }

    fn named_lambda(&mut self, node: Node) -> Option<DefRecord> {
        // expression_statement -> assignment (left, right=lambda)
        let assignment = node.named_child(0)?;
        if assignment.kind() != "assignment" {
            return None;
        }
        let left = assignment.child_by_field_name("left")?;
        if left.kind() != "identifier" {
            return None;
        }
        let right = assignment.child_by_field_name("right")?;
        if right.kind() != "lambda" {
            return None;
        }
        let simple = self.text(left).to_string();
        if simple.is_empty() {
            return None;
        }
        let qn = qualified_name(&self.scope, &simple);
        let (sl, el) = line_range(node);
        let vis = py_vis(&simple);
        Some(DefRecord {
            simple_name: simple,
            qualified_name: qn,
            variant: DefVariant::NamedLambda,
            start_line: sl,
            end_line: el,
            start_byte: node.start_byte() as u32,
            end_byte: node.end_byte() as u32,
            signature_hint: super::extract_signature(self.text(node)),
            visibility: String::new(),
            vis,
            attributes: Vec::new(),
            ..Default::default()
        })
    }

    fn record_import(&mut self, node: Node) {
        let text = self.text(node).trim().to_string();
        let (kind, path, alias) = parse_import(&text);
        let site_line = (node.start_position().row as u32) + 1;
        // An import inside a `def` binds its names in that function only.
        // One in a class body binds them in the class namespace, which
        // the class's statements see and its methods (and nested classes)
        // do not: one record per stretch of the body between them.
        let scopes = match super::import_scope(node, &["function_definition"]) {
            Some(span) => vec![Some(span)],
            None => match py_class_body(node) {
                Some(body) => py_class_stretches(body, node.start_byte() as u32)
                    .into_iter()
                    .map(Some)
                    .collect(),
                None => vec![None],
            },
        };
        for scope in scopes {
            self.facts.imports.push(ImportRecord {
                scope,
                kind: kind.clone(),
                path: path.clone(),
                alias: alias.clone(),
                site_line,
                site_byte: node.start_byte() as u32,
            });
        }
    }

    /// A call's receiver as source text, with an attribute chain rebuilt
    /// from its parts: `(self\n    .repo\n    .quux())` has receiver
    /// `self.repo`, exactly as the one-line `self.repo.quux()` does. The
    /// raw text kept the line break and indentation, so the self-field
    /// lookup missed and the call fell through to duck typing (FINDINGS
    /// A7). Anything that is not an attribute chain keeps its text.
    fn receiver_text(&self, n: Node) -> String {
        if n.kind() == "attribute"
            && let (Some(obj), Some(attr)) = (
                n.child_by_field_name("object"),
                n.child_by_field_name("attribute"),
            )
        {
            return format!("{}.{}", self.receiver_text(obj), self.text(attr));
        }
        self.text(n).to_string()
    }

    fn record_receiver_field(&mut self, assign: Node) {
        let Some(left) = assign.child_by_field_name("left") else {
            return;
        };
        let Some(right) = assign.child_by_field_name("right") else {
            return;
        };
        if self.ctx.indirect_calls {
            self.record_module_write(left);
            if left.kind() == "subscript" {
                self.record_registry_store(assign, left, right);
            }
        }
        if left.kind() == "identifier" && self.scope_is_class.last() == Some(&true) {
            if let Some(fields) = self.receiver_fields.last_mut()
                && let Ok(name) = left.utf8_text(self.source)
            {
                fields.class.insert(name);
            }
            if self.ctx.indirect_calls
                && let Ok(name) = left.utf8_text(self.source)
                && self.registry_classes.last().is_some()
            {
                let kind = if right.kind() == "dictionary"
                    && syntax_items(right).next().is_none()
                {
                    PythonRegistryFieldKind::Dictionary
                } else {
                    PythonRegistryFieldKind::Other
                };
                self.note_registry_field(name, kind);
            }
            return;
        }
        if left.kind() != "attribute" {
            return;
        }
        if let Some(receiver) = &mut self.receiver
            && assign.start_byte() >= receiver.body_start
            && let (Some(obj), Some(attr)) = (
                left.child_by_field_name("object"),
                left.child_by_field_name("attribute"),
            )
            && obj.kind() == "identifier"
            && obj.utf8_text(self.source).ok() == Some(receiver.name)
            && let Ok(name) = attr.utf8_text(self.source)
        {
            receiver.writes.insert(name);
            if self.ctx.indirect_calls {
                if receiver.on_class
                    && receiver_own_copy(assign, right, self.source, receiver.name, name)
                {
                    self.pending_registry_copies.insert(name.to_owned());
                } else {
                    receiver.registry_writes.insert(name);
                }
            }
            if self.ctx.indirect_calls && !receiver.on_class {
                let field = name.to_owned();
                let store = if let Some(method) =
                    receiver_attribute(right, self.source, receiver.name)
                {
                    PythonStore::Bind {
                        field,
                        method: method.to_owned(),
                    }
                } else if right.kind() == "list" && syntax_items(right).next().is_none() {
                    PythonStore::List { field }
                } else if let Some((container, args)) =
                    receiver_list_call(right, self.source, receiver.name, "pop")
                    && syntax_items(args).next().is_none()
                {
                    PythonStore::Pop {
                        field,
                        container: container.to_owned(),
                    }
                } else {
                    PythonStore::Opaque { field }
                };
                receiver.stores.push(store);
            }
        }
    }

    fn record_receiver_push(&mut self, node: Node) {
        if let Some(receiver) = &mut self.receiver
            && !receiver.on_class
            && node.start_byte() >= receiver.body_start
            && let Some((container, args)) =
                receiver_list_call(node, self.source, receiver.name, "append")
        {
            let mut args = syntax_items(args);
            if let Some(arg) = args.next()
                && args.next().is_none()
                && let Some(method) = receiver_attribute(arg, self.source, receiver.name)
            {
                receiver.stores.push(PythonStore::Push {
                    container: container.to_owned(),
                    method: method.to_owned(),
                });
            }
        }
    }

    /// An opaque/rebound field masks a declared or inherited registry.
    fn note_registry_field(&mut self, name: &str, kind: PythonRegistryFieldKind) {
        let Some(state) = self.registry_classes.last_mut() else {
            return;
        };
        if let Some(field) = state.fields.iter_mut().find(|f| f.name == name) {
            if kind == PythonRegistryFieldKind::Other {
                field.kind = kind;
            }
        } else {
            state.fields.push(PythonRegistryField {
                name: name.to_owned(),
                kind,
            });
        }
    }

    /// Module-level assignments may mask a local or imported static name.
    fn record_module_write(&mut self, left: Node) {
        if self.scope.len() != 1 || self.scope_is_class.last() == Some(&true) {
            return;
        }
        match left.kind() {
            "identifier" => {
                let name = self.text(left).to_string();
                if !name.is_empty() {
                    self.module_writes.insert(name);
                }
            }
            "pattern_list" | "tuple" | "list" | "list_pattern" => {
                let mut c = left.walk();
                for t in left.named_children(&mut c) {
                    if t.kind() == "identifier" {
                        let name = self.text(t).to_string();
                        if !name.is_empty() {
                            self.module_writes.insert(name);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// `cls.registry[key_param] = callback_param` inside a classmethod.
    /// Eligibility (bound receiver, classmethod, parameter names) is
    /// settled when the enclosing function finishes.
    fn record_registry_store(&mut self, assign: Node, left: Node, right: Node) {
        if self.registry_classes.is_empty() {
            return;
        }
        let Some(receiver) = self.receiver.as_ref() else {
            return;
        };
        if !receiver.on_class {
            return;
        }
        let Some(base) = left.child_by_field_name("value") else {
            return;
        };
        let Some(registry) = receiver_attribute(base, self.source, receiver.name) else {
            return;
        };
        let Some(key_node) = left.child_by_field_name("subscript") else {
            return;
        };
        if key_node.kind() != "identifier" || right.kind() != "identifier" {
            return;
        }
        let key = self.text(key_node).to_string();
        let callback = self.text(right).to_string();
        if key.is_empty() || callback.is_empty() {
            return;
        }
        let start = assign.start_byte();
        let Some(def) = self
            .facts
            .definitions
            .iter()
            .filter(|d| d.start_byte as usize <= start && d.end_byte as usize > start)
            .max_by_key(|d| d.start_byte)
        else {
            return;
        };
        self.pending_registry_stores.push(PendingRegistryStore {
            method: def.simple_name.clone(),
            method_start: def.start_byte,
            store_byte: assign.start_byte() as u32,
            registry: registry.to_owned(),
            key,
            callback,
            copy: self.pending_registry_copies.contains(registry),
        });
    }

    /// A direct module-level registration call:
    /// `SafeRepresenter.add_representer(str, SafeRepresenter.represent_str)`
    /// and its multiline / keyword forms. Splat arguments make the
    /// positional layout unknowable, so they are skipped whole.
    fn record_registration(&mut self, call: Node) {
        if self.scope.len() != 1 || self.scope_is_class.last() == Some(&true) {
            return;
        }
        let Some(func) = call.child_by_field_name("function") else {
            return;
        };
        if func.kind() != "attribute" {
            return;
        }
        let (Some(obj), Some(method)) = (
            func.child_by_field_name("object"),
            func.child_by_field_name("attribute"),
        ) else {
            return;
        };
        if !matches!(obj.kind(), "identifier" | "attribute") {
            return;
        }
        let Some(args) = call.child_by_field_name("arguments") else {
            return;
        };
        if args.named_child_count() < 2 {
            return;
        }
        let mut recorded = Vec::new();
        for arg in syntax_items(args) {
            let (name, value) = match arg.kind() {
                "list_splat" | "dictionary_splat" => return,
                "keyword_argument" => {
                    let (Some(name), Some(value)) = (
                        arg.child_by_field_name("name"),
                        arg.child_by_field_name("value"),
                    ) else {
                        return;
                    };
                    (Some(self.text(name).to_string()), value)
                }
                _ => (None, arg),
            };
            recorded.push(PythonRegistryArgument {
                name,
                value: registry_static_value(value, self.source),
                key: registry_key(value, self.source),
            });
        }
        let class = self.receiver_text(obj);
        let registration = PythonRegistration {
            class,
            method: self.text(method).to_string(),
            site_byte: call.start_byte() as u32,
            args: recorded,
        };
        self.facts
            .python_registry
            .get_or_insert_with(Default::default)
            .registrations
            .push(registration);
    }

    /// A call through a holder subscript on the bound receiver:
    /// `self.yaml_representers[data_types[0]](self, data)`. The key is
    /// recorded only when the subscript expression is a literal.
    fn record_registry_site(&mut self, call: Node) {
        if self.registry_classes.is_empty() {
            return;
        }
        let Some(receiver) = self.receiver.as_ref() else {
            return;
        };
        let Some(func) = call.child_by_field_name("function") else {
            return;
        };
        if func.kind() != "subscript" {
            return;
        }
        let Some(base) = func.child_by_field_name("value") else {
            return;
        };
        let Some(registry) = receiver_attribute(base, self.source, receiver.name) else {
            return;
        };
        let Some(key_node) = func.child_by_field_name("subscript") else {
            return;
        };
        let key = registry_key(key_node, self.source);
        if key.is_none()
            && matches!(
                key_node.kind(),
                "string" | "concatenated_string" | "integer" | "float"
            )
        {
            // Unsupported literal spellings are not dynamic lookups.
            return;
        }
        self.pending_registry_sites.push(PendingRegistrySite {
            method_start: 0,
            site_line: call.start_position().row as u32 + 1,
            site_byte: call.start_byte() as u32,
            registry: registry.to_owned(),
            name: self.text(func).to_string(),
            key,
        });
    }

    /// Attach this function's pending stores and sites to its class when
    /// its receiver is genuinely bound to the class and never rebound.
    fn commit_registry_method(&mut self, node: Node) {
        let stores = std::mem::take(&mut self.pending_registry_stores);
        let sites = std::mem::take(&mut self.pending_registry_sites);
        let Some(receiver) = self.receiver.as_mut() else {
            return;
        };
        if stores.is_empty() && sites.is_empty() && receiver.registry_writes.is_empty() {
            return;
        }
        let receiver_name = receiver.name;
        let on_class = receiver.on_class;
        let Some(body) = node.child_by_field_name("body") else {
            return;
        };
        if !receiver_unmodified(body, self.source, receiver_name) {
            return;
        }
        let writes = std::mem::take(&mut receiver.registry_writes);
        for field in writes {
            self.note_registry_field(field, PythonRegistryFieldKind::Other);
        }
        let method_start = node.start_byte() as u32;
        let parameters = if on_class {
            node.child_by_field_name("parameters")
                .and_then(|p| registry_parameters(p, self.source))
        } else {
            None
        };
        let Some(state) = self.registry_classes.last_mut() else {
            return;
        };
        for mut site in sites {
            site.method_start = method_start;
            state.sites.push(PythonRegistrySite {
                method_start: site.method_start,
                site_line: site.site_line,
                site_byte: site.site_byte,
                registry: site.registry,
                name: site.name,
                key: site.key,
            });
        }
        let Some(parameters) = parameters else {
            return;
        };
        for store in stores {
            if !parameters.iter().any(|p| p.name == store.key)
                || !parameters.iter().any(|p| p.name == store.callback)
            {
                continue;
            }
            if param_reassigned_before(
                body,
                &store.key,
                store.store_byte as usize,
                self.source,
            ) || param_reassigned_before(
                body,
                &store.callback,
                store.store_byte as usize,
                self.source,
            ) {
                continue;
            }
            state.stores.push(PythonRegistryStore {
                method: store.method,
                method_start: store.method_start,
                registry: store.registry,
                key: store.key,
                callback: store.callback,
                copy: store.copy,
                parameters: parameters.clone(),
            });
        }
    }

    /// Qualify local class names and retain module bindings for shadow checks.
    fn finish_registry(&mut self, module: &str) -> Option<Box<PythonRegistryFacts>> {
        if !self.ctx.indirect_calls {
            return None;
        }
        // A registration spells its class locally (`SafeRepresenter.add_…`);
        // the resolver looks classes up by their declared qualified name,
        // so a class of that name declared in this module is qualified here.
        let mut local_classes: BTreeMap<String, String> = BTreeMap::new();
        let prefix = format!("{module}.");
        for class in &self.facts.classes {
            if let Some(relative) = class.class_qn.strip_prefix(&prefix) {
                local_classes.insert(relative.to_owned(), class.class_qn.clone());
            }
        }
        let shadowed = std::mem::take(&mut self.module_writes);
        if let Some(registry) = self.facts.python_registry.as_mut() {
            // `Shadow = Unknown(); Shadow.register(…)` calls the rebound
            // object, not the class below.
            registry.registrations.retain(|registration| {
                !registration
                    .class
                    .split('.')
                    .next()
                    .is_some_and(|head| shadowed.contains(head))
            });
            for registration in &mut registry.registrations {
                if let Some(qualified) = local_classes.get(&registration.class) {
                    registration.class = qualified.clone();
                }
            }
        }
        let classes = std::mem::take(&mut self.registry_final);
        let mut facts = self.facts.python_registry.take().unwrap_or_default();
        if classes.is_empty() && shadowed.is_empty() && facts.registrations.is_empty() {
            return None;
        }
        facts.classes = classes;
        facts.shadowed_names = shadowed.into_iter().collect();
        Some(facts)
    }

    fn record_delegation(&mut self, node: Node) {
        use cgg_core::facts::PythonDelegate;
        let Some(receiver) = self.receiver.as_mut() else {
            return;
        };
        let Some(func) = node.child_by_field_name("function") else {
            return;
        };
        if node.start_byte() < receiver.body_start || func.kind() != "attribute" {
            return;
        }
        let (Some(obj), Some(method)) = (
            func.child_by_field_name("object"),
            func.child_by_field_name("attribute")
                .and_then(|n| n.utf8_text(self.source).ok()),
        ) else {
            return;
        };
        if obj.kind() == "call"
            && obj.child_by_field_name("function").is_some_and(|n| {
                n.kind() == "identifier" && n.utf8_text(self.source) == Ok("super")
            })
            && obj.child_by_field_name("arguments").is_some_and(|args| {
                let mut items = syntax_items(args);
                let Some(cls) = items.next() else { return true };
                cls.kind() == "identifier"
                    && cls.utf8_text(self.source).is_ok_and(|name| {
                        name == "__class__"
                            || self.scope.iter().rev().nth(1).is_some_and(|c| c == name)
                    })
                    && items.next().is_some_and(|arg| {
                        arg.kind() == "identifier"
                            && arg.utf8_text(self.source) == Ok(receiver.name)
                    })
                    && items.next().is_none()
            })
        {
            receiver
                .delegates
                .push(PythonDelegate::Super(method.into()));
        } else if matches!(obj.kind(), "identifier" | "attribute")
            && node
                .child_by_field_name("arguments")
                .and_then(|args| syntax_items(args).next())
                .is_some_and(|arg| {
                    arg.kind() == "identifier"
                        && arg.utf8_text(self.source) == Ok(receiver.name)
                })
        {
            let class = obj.child_by_field_name("attribute").unwrap_or(obj);
            if let Ok(class) = class.utf8_text(self.source)
                && cgg_core::looks_like_type_name(class)
            {
                receiver.delegates.push(PythonDelegate::Base {
                    site_byte: node.start_byte() as u32,
                    class: class.into(),
                    method: method.into(),
                });
            }
        }
    }

    fn finish_receiver(&mut self, node: Node, receiver: MethodReceiver<'a>) {
        if receiver.calls.is_empty()
            && receiver.writes.is_empty()
            && receiver.stores.is_empty()
            && receiver.delegates.is_empty()
        {
            return;
        }
        let bound = node
            .child_by_field_name("body")
            .is_some_and(|body| receiver_unmodified(body, self.source, receiver.name));
        for &i in &receiver.calls {
            self.facts.references[i].invocant = bound && self.ctx.dynamic_dispatch;
        }
        if bound && !receiver.delegates.is_empty() {
            self.facts
                .python_dispatch
                .get_or_insert_with(Default::default)
                .delegates
                .extend(
                    receiver
                        .delegates
                        .into_iter()
                        .map(|d| (node.start_byte() as u32, d)),
                );
        }
        if bound && let Some(fields) = self.receiver_fields.last_mut() {
            if receiver.on_class {
                fields.class.extend(receiver.writes);
            } else {
                fields.instance.extend(receiver.writes);
                fields.stores.extend(receiver.stores);
            }
            fields
                .calls
                .extend(receiver.calls.into_iter().map(|i| (i, receiver.on_class)));
        }
    }

    fn ref_from_call(&mut self, node: Node) -> Option<RefRecord> {
        let func = node.child_by_field_name("function")?;
        let mut typed_receiver = false;
        let mut invocant = false;
        let (name, receiver) = match func.kind() {
            "identifier" => (self.text(func).to_string(), String::new()),
            "attribute" => {
                // a.b.c  -> name=c, receiver=a.b
                let attr = func.child_by_field_name("attribute")?;
                // `(f).m()`, `(await f).m()`, `Foo().m()`: the value or the
                // class the receiver's shape stands for (`crate::receiver`).
                let recv = func
                    .child_by_field_name("object")
                    .map(|n| {
                        let p = crate::receiver::peel("python", n, self.source);
                        invocant = self.receiver.as_ref().is_some_and(|receiver| {
                            node.start_byte() >= receiver.body_start
                                && p.node.kind() == "identifier"
                                && self.text(p.node) == receiver.name
                        });
                        match p.type_name() {
                            Some(t) => {
                                typed_receiver = true;
                                t
                            }
                            None => self.receiver_text(p.node),
                        }
                    })
                    .unwrap_or_default();
                (self.text(attr).to_string(), recv)
            }
            _ => return None,
        };
        if name.is_empty() {
            return None;
        }
        let site_line = (node.start_position().row as u32) + 1;
        // Keyword names at the call site. They are the cheapest evidence
        // there is for narrowing duck-typed dispatch: a call passing
        // `data=`/`context=` cannot be reaching a method that takes
        // `w, x, y, z`, and cgg was emitting an edge to every one of them.
        let mut kwargs: Vec<String> = Vec::new();
        if let Some(args) = node.child_by_field_name("arguments") {
            let mut c = args.walk();
            for a in args.named_children(&mut c) {
                if a.kind() == "keyword_argument"
                    && let Some(n) = a.child_by_field_name("name")
                {
                    kwargs.push(self.text(n).to_string());
                }
            }
        }
        Some(RefRecord {
            name,
            receiver_hint: receiver,
            site_line,
            site_byte: node.start_byte() as u32,
            kwargs,
            typed_receiver,
            invocant,
            ..Default::default()
        })
    }
}

fn syntax_items(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    (0..node.named_child_count())
        .filter_map(move |i| node.named_child(i as u32))
        .filter(|n| n.kind() != "comment")
}

fn receiver_attribute<'a>(
    node: Node,
    source: &'a [u8],
    receiver: &str,
) -> Option<&'a str> {
    if node.kind() != "attribute" {
        return None;
    }
    let object = node.child_by_field_name("object")?;
    if object.kind() != "identifier" || object.utf8_text(source).ok()? != receiver {
        return None;
    }
    node.child_by_field_name("attribute")?
        .utf8_text(source)
        .ok()
}

fn receiver_list_call<'tree, 'src>(
    node: Node<'tree>,
    source: &'src [u8],
    receiver: &str,
    operation: &str,
) -> Option<(&'src str, Node<'tree>)> {
    if node.kind() != "call" {
        return None;
    }
    let func = node.child_by_field_name("function")?;
    if func.kind() != "attribute"
        || func
            .child_by_field_name("attribute")?
            .utf8_text(source)
            .ok()?
            != operation
    {
        return None;
    }
    let container =
        receiver_attribute(func.child_by_field_name("object")?, source, receiver)?;
    Some((container, node.child_by_field_name("arguments")?))
}

/// Explicit, non-receiver parameters in order, or `None` when the
/// signature is variadic. `/` makes the preceding names positional-only;
/// `*` makes the following ones keyword-only.
fn registry_parameters(
    params: Node<'_>,
    source: &[u8],
) -> Option<Vec<PythonRegistryParameter>> {
    let mut out: Vec<PythonRegistryParameter> = Vec::new();
    let mut keyword_only = false;
    let mut first = true;
    let mut cursor = params.walk();
    for p in params.named_children(&mut cursor) {
        let (name_node, optional) = match p.kind() {
            "identifier" => (p, false),
            "typed_parameter" => {
                let name = p.child_by_field_name("name").or_else(|| {
                    let mut c = p.walk();
                    p.named_children(&mut c).find(|n| n.kind() == "identifier")
                })?;
                (name, false)
            }
            "default_parameter" | "typed_default_parameter" => {
                (p.child_by_field_name("name")?, true)
            }
            "list_splat_pattern" | "dictionary_splat_pattern" => return None,
            "positional_separator" => {
                for param in &mut out {
                    param.keyword = false;
                }
                continue;
            }
            "keyword_separator" => {
                keyword_only = true;
                continue;
            }
            "comment" => continue,
            _ => return None,
        };
        let name = name_node.utf8_text(source).ok()?.to_string();
        if first {
            first = false;
            continue;
        }
        out.push(PythonRegistryParameter {
            name,
            positional: !keyword_only,
            keyword: true,
            optional,
        });
    }
    (!first).then_some(out)
}

/// The literal key of a registration or holder read. Anything dynamic
/// stays `None`.
fn registry_key(node: Node<'_>, source: &[u8]) -> Option<PythonRegistryKey> {
    match node.kind() {
        "none" => Some(PythonRegistryKey::NoneLiteral),
        "integer" => node
            .utf8_text(source)
            .ok()?
            .parse::<i128>()
            .ok()
            .map(PythonRegistryKey::Integer),
        "true" => Some(PythonRegistryKey::Integer(1)),
        "false" => Some(PythonRegistryKey::Integer(0)),
        "string" => {
            let text = node.utf8_text(source).ok()?;
            let quote = text.chars().next().filter(|c| matches!(*c, '\'' | '"'))?;
            let content = text.strip_prefix(quote)?.strip_suffix(quote)?;
            if content.contains(['\\', quote, '\n', '\r']) {
                return None;
            }
            Some(PythonRegistryKey::Text(content.to_owned()))
        }
        _ => None,
    }
}

/// A literal callable argument: a bare name or a dotted reference.
fn registry_static_value(node: Node<'_>, source: &[u8]) -> Option<String> {
    match node.kind() {
        "identifier" => node.utf8_text(source).ok().map(str::to_string),
        "attribute" => {
            registry_static_value(node.child_by_field_name("object")?, source)?;
            node.utf8_text(source).ok().map(str::to_string)
        }
        _ => None,
    }
}

/// Accept only the same-field, no-argument copy in a direct classmethod
/// guard: `if 'field' not in cls.__dict__: cls.field = cls.field.copy()`.
fn receiver_own_copy(
    assign: Node<'_>,
    rhs: Node<'_>,
    source: &[u8],
    receiver: &str,
    field: &str,
) -> bool {
    let Some((holder, args)) = receiver_list_call(rhs, source, receiver, "copy") else {
        return false;
    };
    if holder != field || syntax_items(args).next().is_some() {
        return false;
    }
    let Some(block) = assign.parent().and_then(|statement| statement.parent()) else {
        return false;
    };
    let Some(guard) = block.parent().filter(|n| n.kind() == "if_statement") else {
        return false;
    };
    if guard.child_by_field_name("consequence") != Some(block)
        || guard.child_by_field_name("alternative").is_some()
        || syntax_items(block).count() != 1
        || !guard
            .parent()
            .and_then(|body| body.parent())
            .is_some_and(|method| method.kind() == "function_definition")
    {
        return false;
    }
    let Some(condition) = guard.child_by_field_name("condition") else {
        return false;
    };
    let negated = condition.kind() == "not_operator";
    let condition = if negated {
        syntax_items(condition).next().unwrap_or(condition)
    } else {
        condition
    };
    if condition.kind() != "comparison_operator" {
        return false;
    }
    let mut operands = syntax_items(condition);
    let (Some(key), Some(dict), None) =
        (operands.next(), operands.next(), operands.next())
    else {
        return false;
    };
    receiver_attribute(dict, source, receiver) == Some("__dict__")
        && matches!(registry_key(key, source), Some(PythonRegistryKey::Text(key)) if key == field)
        && std::str::from_utf8(&source[key.end_byte()..dict.start_byte()]).is_ok_and(
            |op| {
                let mut words = op.split_whitespace();
                (negated || words.next() == Some("not"))
                    && words.next() == Some("in")
                    && words.next().is_none()
            },
        )
}

/// Is `name` rebound in `body` before byte `before`? A store of a
/// parameter holds only while the parameter still carries the argument.
fn param_reassigned_before(
    body: Node<'_>,
    name: &str,
    before: usize,
    source: &[u8],
) -> bool {
    let mut pending = vec![body];
    while let Some(n) = pending.pop() {
        if n.start_byte() >= before {
            continue;
        }
        let target = match n.kind() {
            "assignment" | "augmented_assignment" | "for_statement" | "for_in_clause" => {
                n.child_by_field_name("left")
            }
            "named_expression" | "function_definition" | "class_definition" => {
                n.child_by_field_name("name")
            }
            "as_pattern_target"
            | "case_pattern"
            | "delete_statement"
            | "import_statement"
            | "import_from_statement"
            | "global_statement"
            | "nonlocal_statement" => Some(n),
            _ => None,
        };
        if let Some(target) = target
            && target.start_byte() < before
        {
            let mut targets = vec![target];
            while let Some(t) = targets.pop() {
                match t.kind() {
                    "identifier" if t.utf8_text(source).ok() == Some(name) => {
                        return true;
                    }
                    "attribute" | "subscript" => {}
                    _ => targets.extend(t.named_children(&mut t.walk())),
                }
            }
        }
        pending.extend(n.named_children(&mut n.walk()));
    }
    false
}

/// The first positional parameter is passed by the descriptor.
fn first_receiver<'a>(
    node: Node<'_>,
    source: &'a [u8],
    on_class: bool,
) -> Option<MethodReceiver<'a>> {
    let params = node.child_by_field_name("parameters")?;
    let mut pc = params.walk();
    let first = params
        .named_children(&mut pc)
        .find(|n| n.kind() != "comment")?;
    let name = match first.kind() {
        "identifier" => first,
        "typed_parameter" => first.named_child(0)?,
        "default_parameter" | "typed_default_parameter" => {
            first.child_by_field_name("name")?
        }
        _ => return None,
    };
    if name.kind() != "identifier" {
        return None;
    }
    Some(MethodReceiver {
        name: name.utf8_text(source).ok()?,
        body_start: node.child_by_field_name("body")?.start_byte(),
        on_class,
        calls: Vec::new(),
        delegates: Vec::new(),
        writes: BTreeSet::new(),
        stores: Vec::new(),
        registry_writes: BTreeSet::new(),
    })
}

/// Refuse a receiver that can be rebound rather than guessing which
/// branch, loop iteration or closure may change it.
fn receiver_unmodified(body: Node, source: &[u8], name: &str) -> bool {
    let mut pending = vec![body];
    let mut targets = Vec::new();
    while let Some(n) = pending.pop() {
        let target = match n.kind() {
            "assignment" | "augmented_assignment" | "for_statement" | "for_in_clause" => {
                n.child_by_field_name("left")
            }
            "named_expression" | "function_definition" | "class_definition" => {
                n.child_by_field_name("name")
            }
            "as_pattern_target"
            | "case_pattern"
            | "delete_statement"
            | "import_statement"
            | "import_from_statement"
            | "global_statement"
            | "nonlocal_statement" => Some(n),
            _ => None,
        };
        if let Some(target) = target {
            targets.push(target);
            while let Some(t) = targets.pop() {
                match t.kind() {
                    "identifier" if t.utf8_text(source).ok() == Some(name) => {
                        return false;
                    }
                    "attribute" | "subscript" => {} // Mutates an object, not the receiver binding.
                    _ => targets.extend(t.named_children(&mut t.walk())),
                }
            }
        }
        pending.extend(n.named_children(&mut n.walk()));
    }
    true
}

/// Keep a value-position name only where Python's scoping says it can be
/// a function: a bare name the file defines or imports, `self.x` /
/// `cls.x`, or an attribute of an imported module (`views.handler`).
///
/// In a value position `return x`, `obj.attr` and `x is y` are data far
/// more often than functions. A bare name the file neither defines nor
/// imports is a global or builtin, and an attribute of a variable is a
/// field read; resolving either as a call would bind an unrelated
/// same-named function elsewhere, or record doubt against it.
fn retain_scoped_value_refs(facts: &mut FileFacts) {
    if !facts.references.iter().any(|r| r.value_ref) {
        return;
    }
    let mut bound: BTreeSet<String> = facts
        .definitions
        .iter()
        .map(|d| d.simple_name.clone())
        .collect();
    for imp in &facts.imports {
        if imp.kind == "from-import" {
            for item in imp.alias.split(',') {
                let item = item.trim();
                let name = item.rsplit_once(" as ").map_or(item, |(_, a)| a.trim());
                bound.insert(name.to_string());
            }
        } else if !imp.alias.is_empty() {
            bound.insert(imp.alias.clone());
        } else {
            for item in imp.path.split(',') {
                let head = item.trim().split('.').next().unwrap_or("");
                bound.insert(head.to_string());
            }
        }
    }
    facts.references.retain(|r| {
        if !r.value_ref {
            return true;
        }
        let rh = r.receiver_hint.as_str();
        if rh.is_empty() {
            return bound.contains(&r.name);
        }
        let head = rh.split('.').next().unwrap_or("");
        matches!(rh, "self" | "cls") || bound.contains(head)
    });
}

fn parse_import(text: &str) -> (String, String, String) {
    // `import a.b as c` | `import a, b` | `from x import y as z`
    if let Some(rest) = text.strip_prefix("from ")
        && let Some((module, items)) = rest.split_once(" import ")
    {
        // The module goes under `path`; the items list, as one blob the
        // resolver splits on commas, under `alias`. A parenthesised list —
        // `from m import (a, b as c)`, and its multi-line form with a
        // trailing comma — must lose its parentheses and line breaks here,
        // or the first item reaches the resolver as `(a` and the last as
        // `b)` and neither ever binds. Every call through such a name then
        // fell to the same-name fan-out, and past `--fanout-cap` to
        // nothing, which reported live functions as unreferenced.
        let items = items
            .trim()
            .trim_start_matches('(')
            .trim_end_matches(')')
            .replace('\\', " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let items = items.trim().trim_end_matches(',').trim().to_string();
        return ("from-import".into(), module.trim().to_string(), items);
    }
    if let Some(rest) = text.strip_prefix("import ") {
        // `import a, b as c`: one record, path and alias parallel and
        // comma-joined, the form the resolver splits.
        let mut paths: Vec<&str> = Vec::new();
        let mut aliases: Vec<&str> = Vec::new();
        for item in rest.split(',') {
            let item = item.trim();
            match item.split_once(" as ") {
                Some((lhs, alias)) => {
                    paths.push(lhs.trim());
                    aliases.push(alias.trim());
                }
                None => {
                    paths.push(item);
                    aliases.push("");
                }
            }
        }
        return ("import".into(), paths.join(","), aliases.join(","));
    }
    ("import".into(), text.to_string(), String::new())
}

fn qualified_name(scope: &[String], simple: &str) -> String {
    let mut parts: Vec<&str> = scope.iter().map(|s| s.as_str()).collect();
    parts.push(simple);
    parts.join(".")
}

fn line_range(node: Node) -> (u32, u32) {
    let start = (node.start_position().row as u32) + 1;
    let end = (node.end_position().row as u32) + 1;
    (start, end)
}

fn collect_decorators(node: Node, source: &[u8]) -> Vec<String> {
    // In tree-sitter-python a decorated function lives inside
    // `decorated_definition`, where previous siblings are `decorator`
    // nodes. The `function_definition` child stands on its own here;
    // we check the parent.
    let mut out = Vec::new();
    let mut parent = node.parent();
    if let Some(p) = parent
        && p.kind() == "decorated_definition"
    {
        let mut c = p.walk();
        for child in p.children(&mut c) {
            if child.kind() == "decorator" {
                out.push(child.utf8_text(source).unwrap_or("").trim().to_string());
            }
        }
        return out;
    }
    parent = node.prev_sibling();
    while let Some(s) = parent {
        if s.kind() == "decorator" {
            out.push(s.utf8_text(source).unwrap_or("").trim().to_string());
            parent = s.prev_sibling();
        } else {
            break;
        }
    }
    out.reverse();
    out
}

fn starts_uppercase(s: &str) -> bool {
    cgg_core::looks_like_type_name(s)
}

fn constructor_type(func: Node, source: &[u8]) -> Option<String> {
    let name = match func.kind() {
        "identifier" => func.utf8_text(source).ok()?.to_string(),
        "attribute" => func
            .child_by_field_name("attribute")
            .and_then(|a| a.utf8_text(source).ok())
            .map(|s| s.to_string())?,
        _ => return None,
    };
    if starts_uppercase(&name) {
        Some(name)
    } else {
        None
    }
}

/// The module qualifier a constructor call is written with:
/// `pkg.samplers.Sampler(...)` → `pkg.samplers`, `Demo(...)` →
/// `None`. The qualifier travels with the assigned local's type so the
/// resolver can tell two same-named classes apart by where their files
/// sit (a bare spelling names no module and disambiguates nothing).
fn constructor_module(walker: &Walker, func: Node) -> Option<String> {
    if func.kind() != "attribute" {
        return None;
    }
    let obj = func.child_by_field_name("object")?;
    let module = walker.receiver_text(obj);
    (!module.is_empty()).then_some(module)
}

/// The class an annotation types its value as: `Foo`, `mod.Foo`,
/// `Optional[Foo]`, `Foo | None`, `"Foo"` are all `Foo`
/// ([`cgg_core::declared_type`]; the transparent wrappers are the stdlib
/// table's). A container (`list[Foo]`, `dict[str, Foo]`, `Sequence[Foo]`)
/// is not: `self.items.clear()` on a `list[Foo]` runs `list.clear`, and
/// typing the field as `Foo` would bind it to `Foo.clear` if one exists.
/// A union of two real types (`Foo | Bar`) is neither, and is left
/// untyped rather than guessed.
fn annotation_type_stem(raw: &str) -> Option<String> {
    let t = cgg_core::declared_type("python", raw)?;
    if t.contains('[') {
        return None;
    }
    let stem = t.rsplit('.').next().unwrap_or(t).trim();
    if starts_uppercase(stem) {
        Some(stem.to_string())
    } else {
        None
    }
}

/// Scan the class body for `name: Type` annotations and record them as
/// instance-field types.  This is the standalone class-body scan that
/// does not require `ClassFieldDecl` infrastructure.
fn scan_class_annotations(
    class: tree_sitter::Node,
    source: &[u8],
    fields: &mut BTreeMap<String, String>,
) {
    let Some(body) = class.child_by_field_name("body") else {
        return;
    };
    let mut c = body.walk();
    for child in body.named_children(&mut c) {
        let stmt = if child.kind() == "expression_statement" {
            child.named_child(0)
        } else {
            Some(child)
        };
        let Some(stmt) = stmt else {
            continue;
        };
        if stmt.kind() != "assignment" {
            continue;
        }
        record_annotated_instance_field(stmt, source, fields);
    }
}

fn record_annotated_instance_field(
    node: tree_sitter::Node,
    source: &[u8],
    fields: &mut BTreeMap<String, String>,
) {
    let left = node
        .child_by_field_name("left")
        .or_else(|| node.named_child(0));
    let Some(left) = left else {
        return;
    };
    if left.kind() != "identifier" {
        return;
    }
    let Ok(name) = left.utf8_text(source) else {
        return;
    };
    if name.is_empty() {
        return;
    }
    let Some(ty) = node.child_by_field_name("type") else {
        return;
    };
    let Ok(raw) = ty.utf8_text(source) else {
        return;
    };
    let Some(stem) = annotation_type_stem(raw) else {
        return;
    };
    fields.insert(name.to_string(), stem);
}

/// The bases a class header writes, in order. An expression that names
/// no static type (`class C(make_base())`, `class C(*bases)`) becomes
/// [`cgg_core::PY_OPAQUE_BASE`]; keyword arguments (`metaclass=Meta`)
/// are not bases, and `object` is left out (it provides nothing to
/// dispatch and would truncate the prefix as an outside name). Unlike
/// `attrs::base_types`, which drops the opaque
/// ones, this keeps their position so the known prefix before them is
/// still usable.
fn class_bases(node: Node, source: &[u8]) -> Vec<String> {
    let Some(list) = node.child_by_field_name("superclasses") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut cursor = list.walk();
    for arg in list.named_children(&mut cursor) {
        if matches!(arg.kind(), "keyword_argument" | "comment") {
            continue;
        }
        let text = arg.utf8_text(source).unwrap_or("").trim();
        // `object` contributes no method to dispatch and, as an outside
        // base, would otherwise truncate every class that writes it.
        if text == "object" {
            continue;
        }
        if arg.kind() != "list_splat" && python_base_name(text) {
            out.push(text.to_string());
        } else {
            out.push(cgg_core::PY_OPAQUE_BASE.to_string());
        }
    }
    out
}

/// A dotted identifier path with balanced, trailing type arguments:
/// `Base`, `yaml.YAMLObject`, `t.Generic[_T]`.
fn python_base_name(s: &str) -> bool {
    let (head, args) = match s.find('[') {
        Some(i) => (&s[..i], &s[i..]),
        None => (s, ""),
    };
    if head.is_empty()
        || !head.split('.').all(|seg| {
            seg.starts_with(|c: char| c.is_alphabetic() || c == '_')
                && seg.chars().all(|c| c.is_alphanumeric() || c == '_')
        })
    {
        return false;
    }
    if args.is_empty() {
        return true;
    }
    let mut depth = 0i32;
    for c in args.chars() {
        match c {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0 && args.ends_with(']')
}

/// Generic class-level `name = Type(...)` extraction.
///
/// Records every assignment at class body level whose RHS is a call.
/// Framework-agnostic: the Python plugin records what it sees, and
/// framework rules interpret it (e.g. Kivy's rule uses these to
/// recognise `on_<field>` methods as property observers).
fn collect_class_fields(
    class: tree_sitter::Node,
    source: &[u8],
    scope: &[String],
    facts: &mut FileFacts,
) {
    let Some(body) = class.child_by_field_name("body") else {
        return;
    };
    let class_qn = scope.join(".");
    let mut c = body.walk();
    for child in body.named_children(&mut c) {
        if child.kind() != "expression_statement" {
            continue;
        }
        let Some(assign) = child.named_child(0) else {
            continue;
        };
        if assign.kind() != "assignment" {
            continue;
        }
        let Some(left) = assign.child_by_field_name("left") else {
            continue;
        };
        if left.kind() != "identifier" {
            continue;
        }
        let Some(right) = assign.child_by_field_name("right") else {
            continue;
        };
        if right.kind() != "call" {
            continue;
        }
        let Some(func) = right.child_by_field_name("function") else {
            continue;
        };
        let type_name = match func.kind() {
            "identifier" => func.utf8_text(source).unwrap_or(""),
            "attribute" => func
                .child_by_field_name("attribute")
                .and_then(|a| a.utf8_text(source).ok())
                .unwrap_or(""),
            _ => "",
        };
        if type_name.is_empty() {
            continue;
        }
        let Ok(field_name) = left.utf8_text(source) else {
            continue;
        };
        if field_name.is_empty() {
            continue;
        }
        facts.class_fields.push(cgg_core::ClassFieldDecl {
            class_qn: class_qn.clone(),
            field_name: field_name.to_string(),
            type_name: type_name.to_string(),
            line: (assign.start_position().row as u32) + 1,
        });
    }
}

/// Python has no visibility keyword; the underscore convention is the
/// language's actual, universally-followed rule.
fn py_vis(simple: &str) -> cgg_core::Vis {
    if simple.starts_with("__") && simple.ends_with("__") {
        cgg_core::Vis::Public // dunder: part of the protocol surface
    } else if simple.starts_with('_') {
        cgg_core::Vis::Private
    } else {
        cgg_core::Vis::Public
    }
}

/// pytest / unittest lifecycle hook names.
const PY_FIXTURES: &[&str] = &[
    "setUp",
    "tearDown",
    "setUpClass",
    "tearDownClass",
    "setup_module",
    "teardown_module",
    "setup_function",
    "teardown_function",
    "setup_class",
    "teardown_class",
    "setup_method",
    "teardown_method",
];

/// Decide a Python definition's test role.
///
/// Decorator evidence applies everywhere — `@pytest.fixture` is
/// unambiguous wherever it appears. Name evidence is weaker, so it is a
/// separate, softer signal.
fn py_test_role(simple: &str, decorators: &[String]) -> Option<cgg_core::TestRole> {
    for d in decorators {
        let k = d.trim().trim_start_matches('@');
        let k = k.split('(').next().unwrap_or(k).trim();
        if k == "pytest.fixture" || k == "fixture" {
            return Some(cgg_core::TestRole::Fixture);
        }
        if k.starts_with("pytest.mark") {
            return Some(cgg_core::TestRole::Case);
        }
    }
    if PY_FIXTURES.contains(&simple) {
        return Some(cgg_core::TestRole::Fixture);
    }
    if simple.starts_with("test_") {
        return Some(cgg_core::TestRole::Case);
    }
    None
}

/// Names listed in a module's `__all__`.
///
/// Only the literal list/tuple form is read. `__all__ += [...]` and
/// `__all__.extend(...)` are deliberately out of scope: following them
/// means evaluating the module, and a wrong answer here would silently
/// mark real findings as exported.
fn py_dunder_all(tree: &tree_sitter::Tree, source: &[u8]) -> Vec<cgg_core::ExportRecord> {
    let text = |n: tree_sitter::Node| -> String {
        String::from_utf8_lossy(&source[n.byte_range()]).to_string()
    };
    let mut out = Vec::new();
    let mut stack = vec![tree.root_node()];
    while let Some(n) = stack.pop() {
        let mut c = n.walk();
        stack.extend(n.children(&mut c));
        if n.kind() != "assignment" {
            continue;
        }
        let Some(lhs) = n.child_by_field_name("left") else {
            continue;
        };
        if text(lhs).trim() != "__all__" {
            continue;
        }
        let Some(rhs) = n.child_by_field_name("right") else {
            continue;
        };
        let mut rc = rhs.walk();
        for e in rhs.children(&mut rc) {
            if !e.kind().contains("string") {
                continue;
            }
            let name = text(e).trim().trim_matches(['"', '\'']).to_string();
            if !name.is_empty() {
                out.push(cgg_core::ExportRecord {
                    name,
                    kind: "__all__".into(),
                    target: String::new(),
                });
            }
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out.dedup_by(|a, b| a.name == b.name);
    out
}

/// The body (`block`) of the class an import statement is written in
/// directly, not inside a `def` of it.
fn py_class_body(node: Node) -> Option<Node> {
    let mut cur = node.parent();
    while let Some(n) = cur {
        match n.kind() {
            "function_definition" => return None,
            "class_definition" => return n.child_by_field_name("body"),
            _ => {}
        }
        cur = n.parent();
    }
    None
}

/// The stretches of a class body from byte `from` to its end that are
/// not inside the body of a method or a nested class (whose scopes do
/// not see the class namespace).
fn py_class_stretches(body: Node, from: u32) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    let mut start = from;
    let mut c = body.walk();
    for child in body.named_children(&mut c) {
        let inner = if child.kind() == "decorated_definition" {
            child.child_by_field_name("definition")
        } else {
            Some(child)
        };
        // Only the body: decorators, defaults, annotations and bases are
        // evaluated in the class namespace.
        let Some(inner_body) = inner
            .filter(|d| matches!(d.kind(), "function_definition" | "class_definition"))
            .and_then(|d| d.child_by_field_name("body"))
        else {
            continue;
        };
        let (s, e) = (inner_body.start_byte() as u32, inner_body.end_byte() as u32);
        if e <= start {
            continue;
        }
        if s > start {
            out.push((start, s));
        }
        start = e;
    }
    let end = body.end_byte() as u32;
    if end > start {
        out.push((start, end));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use cgg_core::ids::FileId;
    use std::path::PathBuf;
    use tree_sitter::Parser;

    fn extract_with(path: &str, src: &str) -> FileFacts {
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_python::LANGUAGE.into())
            .unwrap();
        let tree = parser.parse(src, None).unwrap();
        PythonPlugin.extract(
            &crate::ExtractCtx::plain(),
            FileId::new(0),
            &PathBuf::from(path),
            &tree,
            src.as_bytes(),
        )
    }

    fn extract(src: &str) -> FileFacts {
        extract_with("m.py", src)
    }

    fn extract_dynamic(src: &str) -> FileFacts {
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_python::LANGUAGE.into())
            .unwrap();
        let tree = parser.parse(src, None).unwrap();
        PythonPlugin.extract(
            &crate::ExtractCtx::plain().with_dynamic_dispatch(true),
            FileId::new(0),
            &PathBuf::from("m.py"),
            &tree,
            src.as_bytes(),
        )
    }

    fn extract_refs(src: &str) -> FileFacts {
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_python::LANGUAGE.into())
            .unwrap();
        let tree = parser.parse(src, None).unwrap();
        PythonPlugin.extract(
            &crate::ExtractCtx::plain().with_reference_sites(true),
            FileId::new(0),
            &PathBuf::from("m.py"),
            &tree,
            src.as_bytes(),
        )
    }

    fn extract_props(src: &str) -> FileFacts {
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_python::LANGUAGE.into())
            .unwrap();
        let tree = parser.parse(src, None).unwrap();
        PythonPlugin.extract(
            &crate::ExtractCtx::plain().with_property_sites(true),
            FileId::new(0),
            &PathBuf::from("m.py"),
            &tree,
            src.as_bytes(),
        )
    }

    /// Property reads in the positions that matter: call arguments,
    /// keyword values, an assignment's right-hand side, a subscript's
    /// object. Only typeable objects — a plain identifier or a
    /// `self.`/`cls.` path — are recorded.
    #[test]
    fn property_reads_captured_from_typeable_objects() {
        let src = "\
import vendor.sparse as sp
class Pipe:
    @property
    def device(self): ...
def process(self, pipeline: Pipe, texture_slat: sp.SparseTensor):
    sample_grid(voxel.feats, voxel.coords, device=pipeline.device)
    width = voxel.shape[1]
    uvs = mesh.uv
    return self.texture
";
        let f = extract_props(src);
        let mut got: Vec<(String, String)> = f
            .references
            .iter()
            .filter(|r| r.property_read)
            .map(|r| (r.receiver_hint.clone(), r.name.clone()))
            .collect();
        got.sort();
        assert_eq!(
            got,
            vec![
                ("mesh".to_string(), "uv".to_string()),
                ("pipeline".to_string(), "device".to_string()),
                ("self".to_string(), "texture".to_string()),
                ("voxel".to_string(), "coords".to_string()),
                ("voxel".to_string(), "feats".to_string()),
                ("voxel".to_string(), "shape".to_string()),
            ]
        );
    }

    /// Reads with no declarative type to consult are not captured: a
    /// call result, a chained tail off neither self nor a name, a
    /// subscript's tail.
    #[test]
    fn untypeable_property_reads_are_not_captured() {
        let src = "\
def f(make, rows, a):
    g(make().shape)
    h(rows[i].feats)
    return a.f.g
";
        let f = extract_props(src);
        assert!(
            f.references.iter().all(|r| !r.property_read),
            "{:?}",
            f.references
        );
    }

    /// Typed parameters land in `param_types` (self excepted, primitives
    /// and containers untyped), a named return in `function_returns`.
    #[test]
    fn declarative_types_recorded_for_the_property_pass() {
        let src = "\
class Pipe:
    def process(self, pipeline: Pipe, count: int, opt: Optional[Foo] = None) -> SparseTensor:
    def other(self) -> int:
        return count
";
        let f = extract_props(src);
        let params: Vec<(String, String)> = f
            .param_types
            .iter()
            .map(|lt| (lt.var_name.clone(), lt.type_name.clone()))
            .collect();
        assert_eq!(
            params,
            vec![
                ("pipeline".to_string(), "Pipe".to_string()),
                ("opt".to_string(), "Foo".to_string()),
            ]
        );
        let rets: Vec<(String, String)> = f
            .function_returns
            .iter()
            .map(|fr| (fr.def_qn.clone(), fr.type_name.clone()))
            .collect();
        assert_eq!(
            rets,
            vec![("m.Pipe.process".to_string(), "SparseTensor".to_string())]
        );
    }

    /// An assignment whose right side is a call links the variable to the
    /// call's line; non-calls are not linked.
    #[test]
    fn call_assignments_link_variable_to_call_line() {
        let src = "\
def f(obj, make):
    voxel = obj.decode_tex_slat(slat)
    plain = make()
    count = 5
    return voxel
";
        let f = extract_props(src);
        let got: Vec<(String, u32)> = f
            .call_assignments
            .iter()
            .map(|ca| (ca.var_name.clone(), ca.site_line))
            .collect();
        // The source literal starts with a newline, so these are lines 2 and 3.
        assert_eq!(
            got,
            vec![("voxel".to_string(), 2), ("plain".to_string(), 3)]
        );
    }

    /// The flag-off contract: an ordinary run records none of this, so
    /// its facts and its graph are byte-identical to before the feature.
    #[test]
    fn property_sites_off_records_nothing() {
        let src = "\
class Pipe:
    def process(self, pipeline: Pipe) -> SparseTensor:
        sample_grid(voxel.feats, device=pipeline.device)
        voxel = pipeline.decode_tex_slat(slat)
";
        let f = extract(src);
        assert!(f.references.iter().all(|r| !r.property_read));
        assert!(f.param_types.is_empty());
        assert!(f.function_returns.is_empty());
        assert!(f.call_assignments.is_empty());
    }

    /// B3: value positions no call encloses.
    #[test]
    fn value_positions_are_value_refs() {
        let src = "def _deco(f): pass\ndef _dflt(): pass\ndef _comp(): pass\ndef _lc(): pass\ndef _ident(): pass\ndef _eq(): pass\ndef _y(): pass\ndef _alt(): pass\nx = 1\n@_deco\ndef f(cb=_dflt):\n    x = {k: _comp for k in ks}\n    y = [_lc for _ in ks]\n    if x is _ident: pass\n    if x == _eq: pass\n    yield _y\n    return self._ret if c else _alt\n";
        let f = extract_refs(src);
        let mut got: Vec<(String, String)> = f
            .references
            .iter()
            .filter(|r| r.value_ref)
            .map(|r| (r.receiver_hint.clone(), r.name.clone()))
            .collect();
        got.sort();
        let mut want: Vec<(String, String)> = [
            ("", "_deco"),
            ("", "_dflt"),
            ("", "_comp"),
            ("", "_lc"),
            ("", "_ident"),
            ("", "_y"),
            ("self", "_ret"),
            ("", "_alt"),
        ]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
        want.sort();
        // `x == _eq` is a comparison, not an identity test; the
        // conditional's condition `c` is not a value; `x` in `x is _ident`
        // is a variable the file does not define as a function.
        assert_eq!(got, want);
        let plain = extract(src);
        assert!(plain.references.iter().all(|r| !r.value_ref));
    }

    /// Near miss: a name the file neither defines nor imports, and an
    /// attribute of a variable, are data in a value position.
    #[test]
    fn unscoped_value_positions_are_not_value_refs() {
        let src = "import views\ndef f(obj):\n    if obj is undefined_global: pass\n    yield obj.attr\n    return views.handler\n";
        let f = extract_refs(src);
        let got: Vec<(String, String)> = f
            .references
            .iter()
            .filter(|r| r.value_ref)
            .map(|r| (r.receiver_hint.clone(), r.name.clone()))
            .collect();
        assert_eq!(got, vec![("views".to_string(), "handler".to_string())]);
    }

    /// `a = b = _f` nests the second assignment on the right of the first.
    #[test]
    fn chained_assignment_names_its_value() {
        let f = extract("a = b = _chain\n");
        assert!(
            f.references.iter().any(
                |r| r.name == "_chain" && r.receiver_hint == cgg_core::VALUE_REF_HINT
            ),
            "{:?}",
            f.references
        );
    }

    /// The name other modules import the file by, for the resolver to map
    /// an import onto the file (FINDINGS A5). A package's `__init__.py` is
    /// importable as the package itself.
    #[test]
    fn packages_hold_the_importable_module_name() {
        let tmp = std::env::temp_dir()
            .join(format!("__cgg_py_importable_{}", std::process::id()));
        let pkg = tmp.join("pkg");
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::write(pkg.join("__init__.py"), "").unwrap();
        let init = extract_with(&pkg.join("__init__.py").to_string_lossy(), "x = 1\n");
        let jobs = extract_with(&pkg.join("jobs.py").to_string_lossy(), "x = 1\n");
        std::fs::remove_dir_all(&tmp).ok();
        assert_eq!(init.packages, vec!["pkg".to_string()]);
        assert_eq!(jobs.packages, vec!["pkg.jobs".to_string()]);
        assert_eq!(extract("x = 1\n").packages, vec!["m".to_string()]);
    }

    /// Names captured as value references (a callable passed as a
    /// value), not as calls.
    fn value_refs(f: &FileFacts) -> Vec<&str> {
        f.references
            .iter()
            .filter(|r| r.receiver_hint == cgg_core::VALUE_REF_HINT)
            .map(|r| r.name.as_str())
            .collect()
    }

    /// A callable passed to an ordinary, non-registrar call is a real
    /// reference. Before this was captured, every one of these read as
    /// a `High`-confidence dead-code finding.
    #[test]
    fn value_ref_in_ordinary_call_is_captured() {
        let f = extract(
            "def _validate_key(ctx, param, value):\n    return value\n\n\
             click.option('--key', callback=_validate_key)\n",
        );
        assert!(
            value_refs(&f).contains(&"_validate_key"),
            "`callback=_validate_key` is a reference; got {:?}",
            value_refs(&f)
        );
    }

    /// `ConfigAttribute[timedelta](get_converter=_make_timedelta)` —
    /// the callee is a subscript, so nothing names it. The arguments
    /// are still references; flask's two `_make_timedelta` definitions
    /// were reported dead on exactly this shape.
    #[test]
    fn value_ref_survives_an_unnameable_callee() {
        let f = extract(
            "def _make_timedelta(v):\n    return v\n\n\
             x = ConfigAttribute[timedelta]('KEY', get_converter=_make_timedelta)\n",
        );
        assert!(
            value_refs(&f).contains(&"_make_timedelta"),
            "a call on a subscript still has arguments; got {:?}",
            value_refs(&f)
        );
    }

    /// The ungated pass must not manufacture routing claims: strings in
    /// an ordinary call are data, and only the framework rules can tell
    /// `'photos#index'` from a log message.
    #[test]
    fn ordinary_call_strings_are_not_captured() {
        let f = extract("def h():\n    pass\n\nlogger.warning('h')\n");
        let strings: Vec<&str> = f
            .references
            .iter()
            .filter(|r| r.receiver_hint == cgg_core::STRING_REF_HINT)
            .map(|r| r.name.as_str())
            .collect();
        assert!(
            strings.is_empty(),
            "an ordinary call must not emit string refs; got {strings:?}"
        );
    }

    /// A registrar called through a file-level alias is captured as the
    /// registrar it stands for.
    #[test]
    fn a_registrar_alias_is_captured_as_the_registrar() {
        let f = extract(
            "def index():\n    pass\n\n\
             register = app.add_url_rule\n\
             register('/x', view_func=index)\n",
        );
        assert!(
            f.references.iter().any(|r| r.name == "index"
                && r.receiver_hint == cgg_core::VALUE_REF_HINT
                && r.context == "app.add_url_rule"
                && r.route == "/x"),
            "{:?}",
            f.references
        );
    }

    /// A registrar verb goes through `capture`, which emits a superset.
    /// Running both passes would double every record.
    #[test]
    fn registrar_call_value_refs_are_not_duplicated() {
        let f = extract(
            "def list_users(req):\n    pass\n\n\
             app.route('/users', list_users)\n",
        );
        let n = value_refs(&f)
            .iter()
            .filter(|n| **n == "list_users")
            .count();
        assert_eq!(n, 1, "expected exactly one record, got {n}");
    }

    /// A dispatch table names its handlers in a value position that no
    /// call encloses.
    #[test]
    fn value_refs_in_an_assigned_dict_are_captured() {
        let f = extract(
            "def _check_status():\n    pass\n\ndef _fetch_updates():\n    pass\n\n\
             DAEMONIZED_TASKS = {\n    'check_status': _check_status,\n\
             \x20   'fetch_updates': _fetch_updates,\n}\n",
        );
        let v = value_refs(&f);
        assert!(
            v.contains(&"_check_status") && v.contains(&"_fetch_updates"),
            "dispatch-table values are references; got {v:?}"
        );
    }

    /// A call on the right-hand side is visited by the walker on its own
    /// turn. Descending into it here as well would emit the callee twice.
    #[test]
    fn assignment_to_a_call_does_not_double_count() {
        let f = extract("def compute():\n    return 1\n\nx = compute()\n");
        let n = f.references.iter().filter(|r| r.name == "compute").count();
        assert_eq!(n, 1, "expected one record for `compute`, got {n}");
    }

    #[test]
    fn free_functions() {
        let f = extract("def a():\n    b()\n\ndef b():\n    pass\n");
        let names: Vec<&str> = f
            .definitions
            .iter()
            .map(|d| d.qualified_name.as_str())
            .collect();
        assert!(names.contains(&"m.a"), "got: {names:?}");
        assert!(names.contains(&"m.b"), "got: {names:?}");
        let refs: Vec<&str> = f.references.iter().map(|r| r.name.as_str()).collect();
        assert!(refs.contains(&"b"));
    }

    #[test]
    fn class_methods_get_class_in_name() {
        let src = r#"
class Foo:
    def bar(self):
        self.baz()
    def baz(self):
        pass
"#;
        let f = extract(src);
        let names: Vec<&str> = f
            .definitions
            .iter()
            .map(|d| d.qualified_name.as_str())
            .collect();
        assert!(names.contains(&"m.Foo.bar"), "got: {names:?}");
        assert!(names.contains(&"m.Foo.baz"), "got: {names:?}");
    }

    #[test]
    fn static_and_class_methods_are_variants() {
        let src = r#"
class C:
    @staticmethod
    def s(): pass
    @classmethod
    def c(cls): pass
    @property
    def p(self): return 1
"#;
        let f = extract(src);
        let by: std::collections::HashMap<_, _> = f
            .definitions
            .iter()
            .map(|d| (d.simple_name.clone(), d.variant))
            .collect();
        assert_eq!(by["s"], DefVariant::StaticMethod);
        assert_eq!(by["c"], DefVariant::ClassMethod);
        assert_eq!(by["p"], DefVariant::Property);
    }

    #[test]
    fn named_lambda_is_callable() {
        let f = extract("inc = lambda x: x + 1\ninc(1)\n");
        let names: Vec<&str> = f
            .definitions
            .iter()
            .map(|d| d.qualified_name.as_str())
            .collect();
        assert!(names.contains(&"m.inc"), "got: {names:?}");
        let defs_by_name: std::collections::HashMap<_, _> = f
            .definitions
            .iter()
            .map(|d| (d.simple_name.clone(), d.variant))
            .collect();
        assert_eq!(defs_by_name["inc"], DefVariant::NamedLambda);
    }

    #[test]
    fn parenthesised_from_import_binds_every_name() {
        // The reporter's exact shape: first name unaliased, the rest
        // aliased, multi-line, trailing comma.
        let (kind, path, items) = parse_import(
            "from client import (\n    create_remediation_request,\n    _create_client as _create_local_client,\n    _get_endpoint as _get_local_endpoint,\n)",
        );
        assert_eq!(kind, "from-import");
        assert_eq!(path, "client");
        assert_eq!(
            items,
            "create_remediation_request, _create_client as _create_local_client, _get_endpoint as _get_local_endpoint"
        );
        let (_, _, one_line) = parse_import("from m import (a, b as c)");
        assert_eq!(one_line, "a, b as c");
        let (_, _, plain) = parse_import("from m import a, b as c");
        assert_eq!(plain, "a, b as c");
        let (kind, path, alias) = parse_import("import a, b as c");
        assert_eq!(
            (kind.as_str(), path.as_str(), alias.as_str()),
            ("import", "a,b", ",c")
        );
    }

    #[test]
    fn imports_parsed() {
        let src = "import a.b\nimport c as d\nfrom x import y as z\n";
        let f = extract(src);
        assert_eq!(f.imports.len(), 3);
        assert_eq!(f.imports[0].kind, "import");
        assert_eq!(f.imports[0].path, "a.b");
        assert_eq!(f.imports[1].path, "c");
        assert_eq!(f.imports[1].alias, "d");
        assert_eq!(f.imports[2].kind, "from-import");
        assert_eq!(f.imports[2].path, "x");
        assert_eq!(f.imports[2].alias, "y as z");
    }

    #[test]
    fn method_calls_captured() {
        let src = "class C:\n    def m(self): self.n()\n    def n(self): pass\n";
        let f = extract(src);
        let refs: Vec<&RefRecord> = f.references.iter().collect();
        assert!(
            refs.iter()
                .any(|r| r.name == "n" && r.receiver_hint == "self"),
            "got: {refs:?}"
        );
    }

    #[test]
    fn init_is_constructor() {
        let src = "class X:\n    def __init__(self): pass\n    def __del__(self): pass\n";
        let f = extract(src);
        let by: std::collections::HashMap<_, _> = f
            .definitions
            .iter()
            .map(|d| (d.simple_name.clone(), d.variant))
            .collect();
        assert_eq!(by["__init__"], DefVariant::Constructor);
        assert_eq!(by["__del__"], DefVariant::Destructor);
    }

    #[test]
    fn async_function() {
        let f = extract("async def a():\n    pass\n");
        assert_eq!(f.definitions[0].variant, DefVariant::AsyncFunction);
    }

    #[test]
    fn nested_function_qualified_name() {
        let src = "def outer():\n    def inner():\n        pass\n";
        let f = extract(src);
        let names: Vec<&str> = f
            .definitions
            .iter()
            .map(|d| d.qualified_name.as_str())
            .collect();
        assert!(names.contains(&"m.outer.inner"), "got: {names:?}");
    }

    #[test]
    fn class_field_declarations_are_extracted() {
        let f = extract(
            "class Label:\n\
             \x20   text = StringProperty('')\n\
             \x20   size = NumericProperty(0)\n\
             \x20   plain = 42\n\
             \x20   def on_text(self, instance, value):\n\
             \x20       pass\n",
        );
        assert_eq!(
            f.class_fields.len(),
            2,
            "only RHS-is-call assignments: {:?}",
            f.class_fields
        );
        assert!(
            f.class_fields
                .iter()
                .any(|cf| cf.field_name == "text" && cf.type_name == "StringProperty"),
            "text field: {:?}",
            f.class_fields
        );
        assert!(
            f.class_fields
                .iter()
                .any(|cf| cf.field_name == "size" && cf.type_name == "NumericProperty"),
            "size field: {:?}",
            f.class_fields
        );
        assert!(
            f.class_fields
                .iter()
                .all(|cf| cf.class_qn.contains("Label")),
            "class_qn must name the class: {:?}",
            f.class_fields
        );
    }

    #[test]
    fn underscore_prefixed_subclass_records_base_types() {
        let f = extract(
            "class _MarkerHoverToolTip(ToolTipButton):\n    def on_mouse_pos(self, *args):\n        pass\n",
        );
        let d = f
            .definitions
            .iter()
            .find(|d| d.simple_name == "on_mouse_pos")
            .expect("on_mouse_pos");
        assert_eq!(d.base_types, ["ToolTipButton"], "bases: {:?}", d.base_types);
        assert_eq!(
            d.variant,
            DefVariant::InherentMethod,
            "a `_Class` method must not be classified as a free function"
        );
    }

    #[test]
    fn opaque_class_bases_keep_their_place_only_in_the_raw_list() {
        let src = "class C(object, make_base(), B, *others, metaclass=M):\n    pass\n";
        let plain = extract(src);
        assert_eq!(plain.classes[0].base_types, ["B"]);
        assert_eq!(
            plain.classes[0].python_bases,
            [cgg_core::PY_OPAQUE_BASE, "B", cgg_core::PY_OPAQUE_BASE]
        );
        let dynamic = extract_dynamic(src);
        assert_eq!(dynamic.classes[0].base_types, ["B"]);
        assert_eq!(
            dynamic.classes[0].python_bases,
            [cgg_core::PY_OPAQUE_BASE, "B", cgg_core::PY_OPAQUE_BASE]
        );
    }

    #[test]
    fn self_field_constructor_is_copied_onto_every_method() {
        let f = extract(
            "class App:\n    def __init__(self):\n        self.controller = Controller()\n    def connect(self):\n        self.controller.open()\n",
        );
        let connect = f
            .definitions
            .iter()
            .find(|d| d.simple_name == "connect")
            .expect("connect");
        assert!(
            f.local_types.iter().any(|t| {
                t.var_name == "self.controller"
                    && t.type_name == "Controller"
                    && t.scope_byte == connect.start_byte
            }),
            "connect should see self.controller: Controller; types: {:?}",
            f.local_types
        );
        let open = f
            .references
            .iter()
            .find(|r| r.name == "open")
            .expect("open");
        assert_eq!(open.receiver_hint, "self.controller");
    }

    #[test]
    fn self_field_constructor_types_also_reach_the_field_table() {
        // fork.5: the declarations the class copies onto its methods
        // also enter the run-wide field table, so ANOTHER file's
        // `window._download` chain can type hop by hop.
        let f = extract(
            "class App:\n    def __init__(self):\n        self.controller = Controller()\n",
        );
        let ft = f
            .field_types
            .iter()
            .find(|t| t.field == "controller")
            .expect("field type recorded");
        assert_eq!(ft.owner, "App");
        assert_eq!(ft.type_name, "Controller");
    }

    #[test]
    fn a_member_read_alias_is_recorded_for_the_resolver() {
        // fork.5: `real_launch = window._download.launch_worker` — a
        // bare call through the local is the member's call. The decl
        // byte is the statement's, the byte the locals walk reads as
        // the binding's declaration, so the resolver can match the two.
        let src = "def test_it():\n    window = MainWindow()\n    real_launch = window._download.launch_worker\n    real_launch(1)\n";
        let f = extract(src);
        let a = f
            .member_aliases
            .iter()
            .find(|a| a.name == "real_launch")
            .expect("alias recorded");
        assert_eq!(a.head, "window._download");
        assert_eq!(a.member, "launch_worker");
        assert_eq!(
            a.decl_byte,
            src.find("real_launch =").unwrap() as u32,
            "decl byte is the statement start"
        );
        // The same-named read is no alias: `x = obj.x` shadows nothing
        // (the locals walk records no binding), so a bare `x()` still
        // names `x` — none is recorded here either.
        let g = extract("def run(obj):\n    handler = obj.handler\n    handler()\n");
        assert!(
            !g.member_aliases.iter().any(|a| a.name == "handler"),
            "same-member read must not be recorded as an alias"
        );
    }

    #[test]
    fn a_module_qualified_constructor_keeps_its_qualifier() {
        // `sampler = pkg.samplers.Sampler(...)`: the local's type is
        // the class stem (owner lookups key on it) with the module it was
        // written through carried beside, so two same-named classes in
        // different modules can be told apart by where their files sit.
        let f = extract(
            "def f(model):\n    sampler = pkg.samplers.Sampler(model, steps=10)\n    return sampler.sample(model)\n",
        );
        let t = f
            .local_types
            .iter()
            .find(|t| t.var_name == "sampler")
            .expect("sampler typed");
        assert_eq!(t.type_name, "Sampler");
        assert_eq!(t.type_module, "pkg.samplers");
        assert!(
            f.module_typed_locals.iter().any(|v| v == "sampler"),
            "a module-qualified constructor is a weak rewrite: {:?}",
            f.module_typed_locals
        );
        // A bare constructor spelling names no module and disambiguates
        // nothing.
        let g = extract("def f():\n    demo = Demo()\n    return demo.run()\n");
        let t = g
            .local_types
            .iter()
            .find(|t| t.var_name == "demo")
            .expect("demo typed");
        assert_eq!(t.type_name, "Demo");
        assert_eq!(t.type_module, "");
        assert!(g.module_typed_locals.is_empty());
    }

    #[test]
    fn a_wrapped_attribute_chain_receiver_matches_the_one_line_form() {
        // FINDINGS A7: the receiver was the object's raw text, line
        // breaks and indentation included, so `self\n.repo` missed the
        // `self.repo` field type and fell through to duck typing.
        let f = extract(
            "class A:\n    def m(self):\n        (self\n            .repo  # why\n            .quux())\n\
             \x20       (self.inner\n            .repo\n            .quux())\n\
             \x20       self.repo.quux()\n",
        );
        let recv: Vec<&str> = f
            .references
            .iter()
            .filter(|r| r.name == "quux")
            .map(|r| r.receiver_hint.as_str())
            .collect();
        assert_eq!(recv, vec!["self.repo", "self.inner.repo", "self.repo"]);
    }

    #[test]
    fn a_receiver_that_is_not_an_attribute_chain_keeps_its_text() {
        // Near miss: calls, subscripts and literals are recorded as
        // written, as before. A parenthesised receiver is the value
        // inside it (FINDINGS C2), as in the one-line form.
        let f = extract(
            "def f(x):\n    x.a(1, 2).m()\n    x[0].m()\n    \"s\".m()\n    (x).m()\n    x.a().b.m()\n",
        );
        let recv: Vec<&str> = f
            .references
            .iter()
            .filter(|r| r.name == "m")
            .map(|r| r.receiver_hint.as_str())
            .collect();
        assert_eq!(recv, vec!["x.a(1, 2)", "x[0]", "\"s\"", "x", "x.a().b"]);
    }

    #[test]
    fn class_annotation_is_an_instance_field_type() {
        let f = extract(
            "class Panel:\n    controller: Controller\n    def go(self):\n        self.controller.open()\n",
        );
        let go = f
            .definitions
            .iter()
            .find(|d| d.simple_name == "go")
            .expect("go");
        assert!(
            f.local_types.iter().any(|t| {
                t.var_name == "self.controller"
                    && t.type_name == "Controller"
                    && t.scope_byte == go.start_byte
            }),
            "annotation missed; types: {:?}",
            f.local_types
        );
    }

    #[test]
    fn annotation_type_stem_skips_none_in_union() {
        assert_eq!(annotation_type_stem("None | Foo"), Some("Foo".to_string()));
        assert_eq!(annotation_type_stem("Foo | None"), Some("Foo".to_string()));
        assert_eq!(
            annotation_type_stem("Optional[Foo]"),
            Some("Foo".to_string())
        );
        assert_eq!(annotation_type_stem("module.Foo"), Some("Foo".to_string()));
        assert_eq!(annotation_type_stem("int"), None);
        assert_eq!(annotation_type_stem("None"), None);
        assert_eq!(annotation_type_stem(""), None);
    }

    #[test]
    fn nested_class_does_not_share_instance_field_types_with_same_named_outer() {
        let f = extract(
            "class App:\n    def __init__(self):\n        self.controller = Controller()\n    def connect(self):\n        pass\n\
             class Other:\n    class App:\n        def __init__(self):\n            self.panel = Panel()\n        def go(self):\n            pass\n",
        );
        let connect = f
            .definitions
            .iter()
            .find(|d| {
                d.qualified_name.ends_with(".App.connect")
                    && !d.qualified_name.contains(".Other.")
            })
            .expect("App.connect");
        let go = f
            .definitions
            .iter()
            .find(|d| d.qualified_name.contains(".Other.App.go"))
            .expect("Other.App.go");
        assert!(
            f.local_types.iter().any(|t| {
                t.var_name == "self.controller"
                    && t.type_name == "Controller"
                    && t.scope_byte == connect.start_byte
            }),
            "outer App.connect should see controller; types: {:?}",
            f.local_types
        );
        assert!(
            !f.local_types.iter().any(|t| {
                t.var_name == "self.controller" && t.scope_byte == go.start_byte
            }),
            "nested Other.App.go must not inherit outer App fields; types: {:?}",
            f.local_types
        );
        assert!(
            f.local_types.iter().any(|t| {
                t.var_name == "self.panel"
                    && t.type_name == "Panel"
                    && t.scope_byte == go.start_byte
            }),
            "nested Other.App.go should see panel; types: {:?}",
            f.local_types
        );
        assert!(
            !f.local_types.iter().any(|t| {
                t.var_name == "self.panel" && t.scope_byte == connect.start_byte
            }),
            "outer App.connect must not inherit nested App fields; types: {:?}",
            f.local_types
        );
    }

    #[test]
    fn value_ref_on_the_right_of_or_is_captured() {
        let f = extract(
            "def _default_request():\n    return 1\n\n\
             handler = x or _default_request\n",
        );
        assert!(
            value_refs(&f).contains(&"_default_request"),
            "`x or _default_request` is a reference; got {:?}",
            value_refs(&f)
        );
    }

    #[test]
    fn a_field_assigned_two_types_is_left_untyped_unless_annotated() {
        let f = extract(
            "class App:\n    def a(self):\n        self.game = Game()\n    def b(self):\n        self.game = BaseGame()\n    def c(self):\n        self.same = Game()\n    def d(self):\n        self.same = Game()\n",
        );
        assert!(
            !f.local_types.iter().any(|t| t.var_name == "self.game"),
            "{:?}",
            f.local_types
        );
        assert!(
            f.local_types
                .iter()
                .any(|t| t.var_name == "self.same" && t.type_name == "Game")
        );
        let f = extract(
            "class App:\n    game: BaseGame\n    def a(self):\n        self.game = Game()\n",
        );
        assert!(
            f.local_types
                .iter()
                .all(|t| t.var_name != "self.game" || t.type_name == "BaseGame"),
            "{:?}",
            f.local_types
        );
        assert!(f.local_types.iter().any(|t| t.var_name == "self.game"));
    }

    #[test]
    fn a_duplicated_function_local_class_is_never_a_receiver_type() {
        let f = extract(
            "class Top:\n    pass\n\ndef test_a():\n    class _Local(Top):\n        pass\n    s = _Local()\n    t = Top()\n    s.run()\n\ndef test_b():\n    class _Local(Top):\n        pass\n\ndef test_c():\n    class _Unique(Top):\n        pass\n    u = _Unique()\n",
        );
        assert!(
            f.local_types
                .iter()
                .any(|t| t.var_name == "u" && t.type_name == "_Unique"),
            "a unique function-local class is typed: {:?}",
            f.local_types
        );
        assert!(
            !f.local_types.iter().any(|t| t.type_name == "_Local"),
            "{:?}",
            f.local_types
        );
        assert!(
            f.local_types
                .iter()
                .any(|t| t.var_name == "t" && t.type_name == "Top"),
            "{:?}",
            f.local_types
        );
    }

    #[test]
    fn function_nested_in_a_method_is_not_a_method() {
        let f = extract(
            "class Plain:\n    def build(self):\n        def _scan(x):\n            return x\n        return _scan(1)\n\nclass _Private:\n    def build(self):\n        def _scan(x):\n            return x\n        return _scan(1)\n",
        );
        for d in f.definitions.iter().filter(|d| d.simple_name == "_scan") {
            assert_eq!(d.variant, DefVariant::FreeFunction, "{}", d.qualified_name);
        }
        for d in f.definitions.iter().filter(|d| d.simple_name == "build") {
            assert_eq!(
                d.variant,
                DefVariant::InherentMethod,
                "{}",
                d.qualified_name
            );
        }
    }

    #[test]
    fn annotation_stem_unwraps_optional_but_not_containers() {
        assert_eq!(
            annotation_type_stem("Controller").as_deref(),
            Some("Controller")
        );
        assert_eq!(
            annotation_type_stem("Optional[Controller]").as_deref(),
            Some("Controller")
        );
        assert_eq!(
            annotation_type_stem("typing.Optional[Controller]").as_deref(),
            Some("Controller")
        );
        assert_eq!(
            annotation_type_stem("Controller | None").as_deref(),
            Some("Controller")
        );
        assert_eq!(
            annotation_type_stem("\"Controller\"").as_deref(),
            Some("Controller")
        );
        assert_eq!(
            annotation_type_stem("Optional['Controller']").as_deref(),
            Some("Controller")
        );
        assert_eq!(
            annotation_type_stem("ui.Controller").as_deref(),
            Some("Controller")
        );
        // A container's element type is not the field's type.
        assert_eq!(annotation_type_stem("list[Controller]"), None);
        assert_eq!(annotation_type_stem("dict[str, Controller]"), None);
        assert_eq!(annotation_type_stem("Sequence[Controller]"), None);
        // Two candidate types is no type.
        assert_eq!(annotation_type_stem("Controller | Other"), None);
        assert_eq!(annotation_type_stem("Union[Controller, Other]"), None);
        assert_eq!(annotation_type_stem("int"), None);
    }

    #[test]
    fn container_annotation_does_not_type_the_field() {
        let f = extract(
            "class Panel:\n    items: list[Controller]\n    def go(self):\n        self.items.clear()\n",
        );
        assert!(
            !f.local_types.iter().any(|t| t.var_name == "self.items"),
            "list[Controller] must not type self.items as Controller: {:?}",
            f.local_types
        );
    }

    #[test]
    fn every_class_records_its_bases_even_without_methods() {
        let f = extract(
            "class Base:\n    def run(self):\n        pass\n\nclass Middle(Base):\n    pass\n\nclass Leaf(Middle):\n    def run(self):\n        pass\n",
        );
        let by_qn: std::collections::BTreeMap<_, _> = f
            .classes
            .iter()
            .map(|c| (c.class_qn.as_str(), c.base_types.clone()))
            .collect();
        assert_eq!(by_qn.get("m.Base"), Some(&vec![]));
        assert_eq!(by_qn.get("m.Middle"), Some(&vec!["Base".to_string()]));
        assert_eq!(by_qn.get("m.Leaf"), Some(&vec!["Middle".to_string()]));
    }
}
