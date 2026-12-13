//! Python class+function registry pairs for the opt-in indirect-call pass.
//!
//! A registry is a class-level empty dict written by a classmethod
//! (`cls.registry[key] = callback`) and read through a bound receiver
//! (`self.registry[key](...)`). Extraction records both halves in
//! [`cgg_core::indirect::PythonRegistryFacts`]; this module joins them.
//!
//! Class identity is exact: a registration's class is looked up in its own
//! file (plus an unambiguous import), then the registrar walks that exact
//! `QualifiedHierarchy` chain. A subclass override of the registrar that
//! has no supported store blocks the inherited registrar instead of
//! falling through to it. Bare class stems are never enough.
//!
//! The field must be a proven class-level `{}` dictionary. An `Other`
//! assignment on the way to the field masks it and drops the site, and two
//! registry names are isolated from each other even on one class.
//!
//! **Copy-on-write.** `if 'r' not in cls.__dict__: cls.r = cls.r.copy()`
//! followed by the store is the PyYAML shape. For a copy-guarded field a
//! registration made through a subclass is held by that subclass: it can
//! be seen from the subclass and its descendants, never from a sibling.
//! Without the guard the class attribute is shared, so the registration is
//! held by the declaring class and is visible to the whole family. A site
//! is likewise scoped to its own class and the classes below it — an
//! ancestor registration applies to a descendant, a sibling registration
//! does not. The copy guard is modelled as a union of ancestor and
//! descendant registrations for the calling class rather than replayed in
//! source order; that is a safe over-approximation when a registration and
//! a copy are interleaved.
//!
//! Keys are exact when the source writes a literal (`None`, text, an
//! integer); a dynamic key accepts every registration. A literal `None`
//! stays distinct from a dynamic key. A proven dictionary call with no
//! matching registration is still emitted, with no targets, so the caller
//! can report it as an unresolved dictionary call.
//!
//! Callbacks resolve to exactly one Python function or method. An unknown
//! or shadowed name, or more than one candidate, contributes nothing.

use std::collections::{HashMap, HashSet};

use cgg_core::indirect::{
    PythonRegistryArgument, PythonRegistryClass, PythonRegistryFieldKind,
    PythonRegistryKey, PythonRegistryParameter, PythonRegistryStore,
};
use cgg_core::{CallableId, CallableKind, FileFacts, FileId, Graph};

use crate::class_scope::QualifiedHierarchy;

/// A proven read of a registry dictionary, and the callables it may run.
pub(crate) struct RegistrySite<'a> {
    pub(crate) src: CallableId,
    pub(crate) file: FileId,
    pub(crate) site_line: u32,
    pub(crate) site_byte: u32,
    pub(crate) name: &'a str,
    pub(crate) targets: Vec<CallableId>,
}

struct StoreRef<'a> {
    field: &'a str,
    write: &'a PythonRegistryStore,
    copy: bool,
}

struct RegEntry {
    holder: String,
    key: Option<PythonRegistryKey>,
    targets: Vec<CallableId>,
}

struct Idx<'a> {
    facts: &'a [FileFacts],
    hier: QualifiedHierarchy,
    by_file: HashMap<FileId, &'a FileFacts>,
    /// Exact class key -> its registry facts.
    classes: HashMap<String, &'a PythonRegistryClass>,
    /// Exact owner key -> simple method name -> its summarized stores.
    stores: HashMap<String, HashMap<&'a str, Vec<StoreRef<'a>>>>,
    /// Module-level definitions, by file and name.
    defs_module: HashMap<(FileId, String), Vec<CallableId>>,
    /// Class methods, by exact file-qualified owner key and name.
    defs_owner: HashMap<String, HashMap<String, Vec<CallableId>>>,
    calls_at: HashMap<(FileId, u32), CallableId>,
    /// (file, module spec) -> files that declare that module.
    modules: HashMap<String, Vec<FileId>>,
    /// `from M import x as y`: (module spec, original name).
    from_bindings: HashMap<FileId, HashMap<&'a str, (&'a str, &'a str)>>,
    /// `import M as y`.
    module_aliases: HashMap<FileId, HashMap<&'a str, &'a str>>,
    /// `from M import *`.
    star_imports: HashMap<FileId, Vec<&'a str>>,
}

fn path_module(path: &std::path::Path) -> Option<String> {
    let p = path.to_string_lossy().replace('\\', "/");
    let stem = p.strip_suffix(".pyi").or_else(|| p.strip_suffix(".py"))?;
    let stem = stem.strip_suffix("/__init__").unwrap_or(stem);
    let dotted = stem.trim_matches('/').replace('/', ".");
    (!dotted.is_empty()).then_some(dotted)
}

fn base_module(f: &FileFacts) -> Option<String> {
    f.packages.first().cloned().or_else(|| path_module(&f.path))
}

impl<'a> Idx<'a> {
    fn build(graph: &Graph, facts: &'a [FileFacts]) -> Self {
        let mut ix = Idx {
            facts,
            hier: QualifiedHierarchy::build(facts),
            by_file: HashMap::new(),
            classes: HashMap::new(),
            stores: HashMap::new(),
            defs_module: HashMap::new(),
            defs_owner: HashMap::new(),
            calls_at: HashMap::new(),
            modules: HashMap::new(),
            from_bindings: HashMap::new(),
            module_aliases: HashMap::new(),
            star_imports: HashMap::new(),
        };
        for f in facts {
            if f.language != "python" {
                continue;
            }
            ix.by_file.insert(f.file, f);
            for m in f.packages.iter().cloned().chain(base_module(f)) {
                let files = ix.modules.entry(m).or_default();
                if !files.contains(&f.file) {
                    files.push(f.file);
                }
            }
            let Some(rf) = f.python_registry.as_deref() else {
                continue;
            };
            for c in &rf.classes {
                if let Some(key) = ix.hier.class_key(f.file, &c.owner) {
                    ix.classes.insert(key.to_string(), c);
                }
            }
            let mut from = Vec::new();
            let mut aliases = Vec::new();
            let mut stars = Vec::new();
            for imp in &f.imports {
                match imp.kind.as_str() {
                    "from-import" => {
                        for item in imp.alias.split(',') {
                            let (orig, local) = match item.trim().split_once(" as ") {
                                Some((o, l)) => (o.trim(), l.trim()),
                                None => (item.trim(), item.trim()),
                            };
                            if orig.is_empty() || local.is_empty() {
                                continue;
                            }
                            if local == "*" {
                                stars.push(imp.path.as_str());
                            } else {
                                from.push((local, (imp.path.as_str(), orig)));
                            }
                        }
                    }
                    "import" => {
                        if !imp.alias.is_empty() {
                            aliases.push((imp.alias.as_str(), imp.path.as_str()));
                        }
                    }
                    _ => {}
                }
            }
            ix.from_bindings.entry(f.file).or_default().extend(from);
            ix.module_aliases.entry(f.file).or_default().extend(aliases);
            ix.star_imports.entry(f.file).or_default().extend(stars);
        }

        for node in graph.callables.values() {
            if node.language != "python"
                || node.synthetic
                || node.qualified_name.starts_with('<')
                || !matches!(node.kind, CallableKind::Function | CallableKind::Method)
            {
                continue;
            }
            ix.calls_at.insert((node.file, node.start_byte), node.id);
            match ix.hier.def_key(node.file, node.start_byte) {
                Some(owner) => ix
                    .defs_owner
                    .entry(owner.to_string())
                    .or_default()
                    .entry(node.simple_name.clone())
                    .or_default()
                    .push(node.id),
                None => {
                    if let Some((owner, _)) = node.qualified_name.rsplit_once('.')
                        && ix
                            .by_file
                            .get(&node.file)
                            .and_then(|f| base_module(f))
                            .is_some_and(|m| {
                                owner == m
                                    || owner.strip_suffix(".__init__") == Some(m.as_str())
                            })
                    {
                        ix.defs_module
                            .entry((node.file, node.simple_name.clone()))
                            .or_default()
                            .push(node.id);
                    }
                }
            }
        }
        ix.index_stores(graph);
        ix
    }

    /// Index each summarized write by its declaration identity.
    fn index_stores(&mut self, graph: &Graph) {
        for f in self.facts {
            let Some(rf) = f.python_registry.as_deref() else {
                continue;
            };
            for c in &rf.classes {
                let Some(key) = self.hier.class_key(f.file, &c.owner) else {
                    continue;
                };
                for store in &c.stores {
                    if self.hier.def_key(f.file, store.method_start) != Some(key) {
                        continue;
                    }
                    let method_ok = self
                        .calls_at
                        .get(&(f.file, store.method_start))
                        .and_then(|id| graph.callables.get(id))
                        .is_some_and(|n| n.simple_name == store.method);
                    if !method_ok {
                        continue;
                    }

                    self.stores
                        .entry(key.to_string())
                        .or_default()
                        .entry(store.method.as_str())
                        .or_default()
                        .push(StoreRef {
                            field: store.registry.as_str(),
                            write: store,
                            copy: store.copy,
                        });
                }
            }
        }
    }

    fn module_file(&self, caller: FileId, spec: &str) -> Option<FileId> {
        let abs = if spec.starts_with('.') {
            let dots = spec.chars().take_while(|c| *c == '.').count();
            let rest = spec[dots..].trim_matches('.');
            let base = self.by_file.get(&caller).and_then(|f| base_module(f))?;
            let mut segs: Vec<&str> = base.split('.').collect();
            let is_pkg = self
                .by_file
                .get(&caller)
                .and_then(|f| f.path.file_name())
                .is_some_and(|n| n == "__init__.py");
            let pops = if is_pkg { dots.saturating_sub(1) } else { dots };
            for _ in 0..pops {
                segs.pop()?;
            }
            if !rest.is_empty() {
                segs.extend(rest.split('.'));
            }
            segs.join(".")
        } else {
            spec.to_string()
        };
        let files = self.modules.get(&abs)?;
        match files.as_slice() {
            [one] => Some(*one),
            _ => {
                let dir = self.by_file.get(&caller).and_then(|f| f.path.parent());
                let mut near = files
                    .iter()
                    .copied()
                    .filter(|f| self.by_file.get(f).and_then(|x| x.path.parent()) == dir);
                let first = near.next()?;
                near.next().is_none().then_some(first)
            }
        }
    }

    fn class_at(&self, key: &str) -> Option<&'a PythonRegistryClass> {
        self.classes.get(key).copied()
    }

    fn push_class(&self, out: &mut Vec<(FileId, String)>, file: FileId, owner: &str) {
        let qualified;
        let key = if let Some(key) = self.hier.class_key(file, owner) {
            key
        } else {
            let Some(module) = self.by_file.get(&file).and_then(|f| base_module(f))
            else {
                return;
            };
            qualified = format!("{module}.{owner}");
            let Some(key) = self.hier.class_key(file, &qualified) else {
                return;
            };
            key
        };
        if !out.iter().any(|(f, k)| *f == file && k == key) {
            out.push((file, key.to_string()));
        }
    }

    /// Exact same-file classes, then exact import identities, for a
    /// written class expression.
    fn class_candidates(&self, file: FileId, text: &str) -> Vec<(FileId, String)> {
        let mut out = Vec::new();
        if self.hier.class_key(file, text).is_some() {
            self.push_class(&mut out, file, text);
            return out;
        }
        // Bare and nested callback references are written relative to the
        // enclosing module, while class records carry its prefix.
        if let Some(module) = self.by_file.get(&file).and_then(|f| base_module(f)) {
            self.push_class(&mut out, file, &format!("{module}.{text}"));
        }
        if out.is_empty()
            && let Some(f) = self.by_file.get(&file)
        {
            // The class record carries the module prefix; the callback is
            // written lexically. Match the qualified suffix in this file.
            let suffix = format!(".{text}");
            for c in &f.classes {
                if c.class_qn == text || c.class_qn.ends_with(&suffix) {
                    self.push_class(&mut out, file, &c.class_qn);
                }
            }
        }
        if !out.is_empty() {
            return out;
        }
        if !text.contains('.') {
            if let Some((spec, orig)) =
                self.from_bindings.get(&file).and_then(|m| m.get(text))
                && let Some(target) = self.module_file(file, spec)
            {
                self.push_class(&mut out, target, orig);
            }
            if let Some(star) = self.star_imports.get(&file) {
                for spec in star {
                    if let Some(target) = self.module_file(file, spec) {
                        self.push_class(&mut out, target, text);
                    }
                }
            }
            return out;
        }
        // A module alias (or plain dotted module) followed by a class.
        let (head, tail) = text.split_once('.').unwrap();
        if let Some(spec) = self.module_aliases.get(&file).and_then(|m| m.get(head))
            && let Some(target) = self.module_file(file, spec)
        {
            self.push_class(&mut out, target, tail);
        }
        if let Some((module, member)) = text.rsplit_once('.')
            && let Some(target) = self.module_file(file, module)
        {
            self.push_class(&mut out, target, member);
        }
        out
    }

    fn unique_class(&self, file: FileId, text: &str) -> Option<(FileId, String)> {
        let c = self.class_candidates(file, text);
        (c.len() == 1).then(|| c[0].clone())
    }

    fn module_defs(&self, file: FileId, name: &str) -> Vec<CallableId> {
        self.defs_module
            .get(&(file, name.to_string()))
            .cloned()
            .unwrap_or_default()
    }

    fn owner_defs(&self, owner: &str, name: &str) -> Vec<CallableId> {
        self.defs_owner
            .get(owner)
            .and_then(|m| m.get(name))
            .cloned()
            .unwrap_or_default()
    }

    fn module_expr(&self, file: FileId, expr: &str) -> Vec<FileId> {
        let (head, rest) = expr.split_once('.').unwrap_or((expr, ""));
        let spec = match self.module_aliases.get(&file).and_then(|m| m.get(head)) {
            Some(spec) => {
                if rest.is_empty() {
                    (*spec).to_string()
                } else {
                    format!("{spec}.{rest}")
                }
            }
            None => expr.to_string(),
        };
        self.module_file(file, &spec).into_iter().collect()
    }

    /// One exact target for a written callback, or nothing.
    fn callback_targets(
        &self,
        file: FileId,
        value: &str,
        shadowed: &HashSet<&str>,
    ) -> Vec<CallableId> {
        let exact = |v: Vec<CallableId>| {
            if v.len() == 1 { v } else { Vec::new() }
        };
        if let Some((prefix, name)) = value.rsplit_once('.') {
            let head = prefix.split('.').next().unwrap_or(prefix);
            let simple = prefix.rsplit('.').next().unwrap_or(prefix);
            if shadowed.contains(head) || shadowed.contains(simple) {
                return Vec::new();
            }
            if let Some((_, owner)) = self.unique_class(file, prefix) {
                return exact(self.owner_defs(&owner, name));
            }
            let files = self.module_expr(file, prefix);
            if let [target] = files.as_slice() {
                return exact(self.module_defs(*target, name));
            }
            return Vec::new();
        }
        if shadowed.contains(value) {
            return Vec::new();
        }
        let local = self.module_defs(file, value);
        if !local.is_empty() {
            return exact(local);
        }
        if let Some((spec, orig)) =
            self.from_bindings.get(&file).and_then(|m| m.get(value))
            && let Some(target) = self.module_file(file, spec)
        {
            return exact(self.module_defs(target, orig));
        }
        let mut star = Vec::new();
        if let Some(specs) = self.star_imports.get(&file) {
            for spec in specs {
                if let Some(target) = self.module_file(file, spec) {
                    star.extend(self.module_defs(target, value));
                }
            }
        }
        if star.len() == 1 { star } else { Vec::new() }
    }

    fn ancestors(&self, key: &str) -> Vec<String> {
        self.hier.ancestors("python", key).as_ref().clone()
    }

    fn is_ancestor(&self, ancestor: &str, key: &str) -> bool {
        self.hier
            .ancestors("python", key)
            .iter()
            .any(|a| a == ancestor)
    }

    /// The key of the nearest class in `key`'s chain that declares
    /// `field` as a dictionary. `None` when a nearer class masks the field
    /// with an opaque assignment. A copy-on-write is a store effect, not a
    /// declaration, so it does not hide the dictionary's owner.
    fn nearest_field(&self, key: &str, field: &str) -> Option<String> {
        let mut chain = vec![key.to_string()];
        chain.extend(self.ancestors(key));
        for k in chain {
            if let Some(found) = self
                .class_at(&k)
                .and_then(|c| c.fields.iter().find(|f| f.name == field))
            {
                return (found.kind == PythonRegistryFieldKind::Dictionary).then_some(k);
            }
        }
        None
    }

    fn declares(&self, key: &str, field: &str) -> bool {
        self.class_at(key)
            .is_some_and(|c| c.fields.iter().any(|f| f.name == field))
    }

    /// Whether a registration held by `holder`, stored by `owner`, is in
    /// scope at a site in `site_class`, with no field override between
    /// them.
    fn applies(&self, holder: &str, owner: &str, field: &str, site_class: &str) -> bool {
        if holder == site_class {
            return self
                .nearest_field(site_class, field)
                .is_some_and(|o| o == owner);
        }
        if self.is_ancestor(holder, site_class) {
            return !self
                .ancestors(site_class)
                .into_iter()
                .filter(|k| k == site_class || self.is_ancestor(holder, k))
                .any(|k| self.declares(&k, field));
        }
        if self.is_ancestor(site_class, holder) {
            return !self
                .ancestors(holder)
                .into_iter()
                .filter(|k| k != holder && self.is_ancestor(site_class, k))
                .any(|k| self.declares(&k, field));
        }
        false
    }

    /// Whether the class family has a registrar store for `field`.
    fn participates(&self, class: &str, field: &str) -> bool {
        let mut chain = vec![class.to_string()];
        chain.extend(self.ancestors(class));
        chain.into_iter().any(|k| {
            self.stores
                .get(&k)
                .is_some_and(|m| m.values().flatten().any(|s| s.field == field))
        })
    }

    /// The registrar stores for `method`, walking from the registered
    /// class to its bases. The first class that defines the method wins;
    /// with no supported store there, the inherited registrar is blocked.
    fn registrar_stores(&self, class: &str, method: &str) -> Option<&[StoreRef<'a>]> {
        let mut chain = vec![class.to_string()];
        chain.extend(self.ancestors(class));
        for key in chain {
            if let Some(defs) = self.defs_owner.get(&key).and_then(|m| m.get(method)) {
                if defs.len() != 1 {
                    return None;
                }
                return self.stores.get(&key)?.get(method).map(Vec::as_slice);
            }
        }
        None
    }
}

/// Bind a registration's arguments to a store's explicit parameters.
/// Positional fills are in order, keywords by name, no duplicate filling
/// and no missing required parameter. Returns the key and callback
/// arguments.
fn bind<'a>(
    store: &PythonRegistryStore,
    args: &'a [PythonRegistryArgument],
) -> Option<(&'a PythonRegistryArgument, &'a PythonRegistryArgument)> {
    let params: &[PythonRegistryParameter] = &store.parameters;
    let mut slots: Vec<Option<&'a PythonRegistryArgument>> = vec![None; params.len()];
    let mut next_pos = 0usize;
    for arg in args {
        let slot = match arg.name.as_deref() {
            Some(name) => {
                let i = params.iter().position(|p| p.name == name && p.keyword)?;
                if slots[i].is_some() {
                    return None;
                }
                i
            }
            None => {
                while next_pos < params.len() && !params[next_pos].positional {
                    next_pos += 1;
                }
                let i = next_pos;
                if i >= params.len() || slots[i].is_some() {
                    return None;
                }
                next_pos += 1;
                i
            }
        };
        slots[slot] = Some(arg);
    }
    if params
        .iter()
        .zip(&slots)
        .any(|(p, s)| !p.optional && s.is_none())
    {
        return None;
    }
    let key = params
        .iter()
        .position(|p| p.name == store.key)
        .and_then(|i| slots[i])?;
    let callback = params
        .iter()
        .position(|p| p.name == store.callback)
        .and_then(|i| slots[i])?;
    Some((key, callback))
}

/// Resolve every proven registry read in the requested files.
pub(crate) fn collect<'a>(
    graph: &Graph,
    facts: &'a [FileFacts],
) -> Vec<RegistrySite<'a>> {
    if !facts.iter().any(|f| {
        f.python_registry
            .as_ref()
            .is_some_and(|r| !r.classes.is_empty())
    }) {
        return Vec::new();
    }
    let ix = Idx::build(graph, facts);

    let mut regs: HashMap<String, HashMap<&str, Vec<RegEntry>>> = HashMap::new();
    for f in facts {
        let Some(rf) = f.python_registry.as_deref() else {
            continue;
        };
        let shadowed: HashSet<&str> =
            rf.shadowed_names.iter().map(String::as_str).collect();
        for reg in &rf.registrations {
            let head = reg.class.split('.').next().unwrap_or(&reg.class);
            let simple = reg.class.rsplit('.').next().unwrap_or(&reg.class);
            if shadowed.contains(head) || shadowed.contains(simple) {
                continue;
            }
            let Some((_, class)) = ix.unique_class(f.file, &reg.class) else {
                continue;
            };
            let Some(stores) = ix.registrar_stores(&class, &reg.method) else {
                continue;
            };
            for s in stores {
                let Some((ka, ca)) = bind(s.write, &reg.args) else {
                    continue;
                };
                let Some(cb) = ca.value.as_deref() else {
                    continue;
                };
                let mut targets = ix.callback_targets(f.file, cb, &shadowed);
                targets.sort_unstable();
                targets.dedup();
                if targets.is_empty() {
                    continue;
                }
                let Some(effective) = ix.nearest_field(&class, s.field) else {
                    continue;
                };
                let holder = if s.copy {
                    class.clone()
                } else {
                    effective.clone()
                };
                regs.entry(effective)
                    .or_default()
                    .entry(s.field)
                    .or_default()
                    .push(RegEntry {
                        holder,
                        key: ka.key.clone(),
                        targets,
                    });
            }
        }
    }

    let mut out = Vec::new();
    for f in facts {
        let Some(rf) = f.python_registry.as_deref() else {
            continue;
        };
        for c in &rf.classes {
            let Some(class) = ix.hier.class_key(f.file, &c.owner) else {
                continue;
            };
            for site in &c.sites {
                let Some(src) = ix.calls_at.get(&(f.file, site.method_start)) else {
                    continue;
                };
                let Some(owner) = ix.nearest_field(class, &site.registry) else {
                    continue;
                };
                if !ix.participates(class, &site.registry) {
                    continue;
                }
                let mut targets: Vec<CallableId> = Vec::new();
                for r in regs
                    .get(&owner)
                    .and_then(|m| m.get(site.registry.as_str()))
                    .into_iter()
                    .flatten()
                {
                    if !ix.applies(&r.holder, &owner, &site.registry, class) {
                        continue;
                    }
                    if let Some(k) = &site.key
                        && r.key.as_ref() != Some(k)
                    {
                        continue;
                    }
                    targets.extend(r.targets.iter().copied());
                }
                targets.sort_unstable();
                targets.dedup();
                out.push(RegistrySite {
                    src: *src,
                    file: f.file,
                    site_line: site.site_line,
                    site_byte: site.site_byte,
                    name: site.name.as_str(),
                    targets,
                });
            }
        }
    }
    out
}
