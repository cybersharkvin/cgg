//! Class identity for the inheritance pass: which declared class a base
//! written in a class header names.
//!
//! [`crate::dispatch::ClassHierarchy`] keys classes by bare name, so two
//! unrelated `Shape`s in different packages, namespaces or modules share
//! one node and each other's subclasses. That over-approximation is what
//! dead-code wants from its own hierarchy queries, but it makes
//! [`crate::dispatch::inheritance_fanout`] link `a.Shape.draw` to an
//! unrelated `b.Circle.draw`. This module keys a class by where it is
//! declared and resolves each base as the language would, through the
//! declaring file's scopes and imports.
//!
//! The narrowing is one-sided. A base the source settles (a nested or
//! inherited member type, an import, the same package, namespace or
//! file) binds the class it names; one that names a type outside the
//! tree binds nothing; one this module cannot place keeps the old
//! reading, every declared class of that bare name. Java alone treats an
//! unplaced *simple* name as outside the tree, because Java's rules
//! leave it nowhere else to come from.
//!
//! Three name spaces, by language ([`space`]):
//!
//! * dotted — Java, Kotlin, Groovy, C#, Scala, PHP, Ruby: a class is its
//!   package/namespace path plus its owner path (`a.Outer.Inner`). The
//!   qualified names of the first four already carry the package; Scala
//!   and PHP add the package or namespace their files declare; Ruby's
//!   `A::B::C` is its lexical path.
//! * module — TypeScript, JavaScript, Python, Dart, Solidity: a class is
//!   its file plus its owner path; imports name files.
//! * bare — Swift: one module per build target, which the tree does not
//!   record, and no import narrower than a module. Keyed by bare name, as
//!   before.
//!
//! Python alone gets a full C3 linearization ([`QualifiedHierarchy::python_mros`])
//! from those declaration-identity bases. An unresolved base is an
//! outside type and stays as a terminal label; a base expression that
//! names no type stays as `PY_OPAQUE_BASE`. A class whose order is
//! inconsistent or cyclic, or whose base is ambiguous between two
//! imports, has no linearization past that point.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use cgg_core::FileFacts;
use cgg_core::ids::FileId;

use crate::dispatch::{CLASS_RECORDS_ARE_EXACT, INHERITANCE_LANGS, type_stem};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Space {
    Dotted,
    Module,
    Bare,
}

/// How `language` names a class across the tree (see the module docs).
pub(crate) fn space(language: &str) -> Space {
    match language {
        "java" | "kotlin" | "groovy" | "csharp" | "scala" | "php" | "ruby" => {
            Space::Dotted
        }
        "typescript" | "javascript" | "python" | "dart" | "solidity" => Space::Module,
        _ => Space::Bare,
    }
}

/// What an imported name refers to.
#[derive(Clone, Debug)]
enum Target {
    /// A dotted type path (`a.b.Shape`).
    Path(String),
    /// A name in a module (`name: Some`) or the module itself (`None`).
    Module { spec: String, name: Option<String> },
}

/// The name context of one file.
struct FileNames {
    language: String,
    /// The file's index in `facts`.
    idx: usize,
    /// The file's path, `/`-separated.
    path: String,
    /// Python: the module prefix every qualified name in the file starts
    /// with (`shape.`).
    qn_prefix: String,
    /// C#: the file-scoped namespace (`namespace A.B;`), which the
    /// plugin's qualified names leave out.
    file_namespace: String,
    /// The namespaces the file declares (Java/Kotlin/C# `packages`, the
    /// Scala package, the PHP namespace), dotted.
    namespaces: Vec<String>,
    /// Imported simple name -> what it names.
    singles: HashMap<String, Target>,
    /// On-demand imports: dotted packages (`import a.*`, `using A;`) or
    /// modules imported whole (Dart, Solidity, Python `from m import *`).
    wildcards: Vec<String>,
    /// Python `import a.b` with no alias: names reachable as `a.b.X`.
    plain_modules: Vec<String>,
}

fn last_segment(path: &str) -> &str {
    path.rsplit(['.', '\\', '/']).next().unwrap_or(path)
}

fn dotted(path: &str) -> String {
    path.trim()
        .trim_start_matches('\\')
        .replace("::", ".")
        .replace('\\', ".")
}

/// `X as Y` -> (`X`, `Y`); `X` -> (`X`, `X`).
fn split_alias(alias: &str) -> (&str, &str) {
    match alias.split_once(" as ") {
        Some((orig, local)) => (orig.trim(), local.trim()),
        None => (alias.trim(), alias.trim()),
    }
}

impl FileNames {
    fn of(idx: usize, f: &FileFacts) -> Self {
        let mut names = FileNames {
            language: f.language.clone(),
            idx,
            path: f.path.to_string_lossy().replace('\\', "/"),
            qn_prefix: String::new(),
            file_namespace: String::new(),
            namespaces: Vec::new(),
            singles: HashMap::new(),
            wildcards: Vec::new(),
            plain_modules: Vec::new(),
        };
        match f.language.as_str() {
            "java" | "kotlin" | "csharp" => {
                names.namespaces = f.packages.iter().map(|p| dotted(p)).collect();
                // A C# block namespace heads every qualified name in it; a
                // file-scoped one heads none.
                if let [ns] = names.namespaces.as_slice()
                    && f.language == "csharp"
                {
                    let head = format!("{ns}.");
                    let qualified = f
                        .classes
                        .iter()
                        .map(|c| c.class_qn.as_str())
                        .chain(f.definitions.iter().map(|d| d.qualified_name.as_str()))
                        .any(|q| q.starts_with(&head));
                    if !qualified {
                        names.file_namespace = ns.clone();
                    }
                }
            }
            "python" => {
                if let Some(m) = f.packages.first() {
                    names.qn_prefix = format!("{m}.");
                }
            }
            _ => {}
        }
        for imp in &f.imports {
            let path = imp.path.trim();
            if path.is_empty() {
                continue;
            }
            match (f.language.as_str(), imp.kind.as_str()) {
                ("java", "import") => match path.strip_suffix(".*") {
                    Some(pkg) => names.wildcards.push(pkg.to_string()),
                    None => {
                        let alias = if imp.alias.is_empty() {
                            last_segment(path)
                        } else {
                            imp.alias.as_str()
                        };
                        names
                            .singles
                            .insert(alias.to_string(), Target::Path(path.to_string()));
                    }
                },
                // Both plugins record `import b.*` as path `b`, alias `b`:
                // a lowercase last segment is a package, not a type.
                ("kotlin" | "groovy", "import") => {
                    let path = path.trim_end_matches(".*");
                    let last = last_segment(path);
                    let alias = if imp.alias.is_empty() {
                        last
                    } else {
                        imp.alias.as_str()
                    };
                    if alias != last || cgg_core::looks_like_type_name(last) {
                        names
                            .singles
                            .insert(alias.to_string(), Target::Path(path.to_string()));
                    } else {
                        names.wildcards.push(path.to_string());
                    }
                }
                ("csharp", "using") => {
                    let p = path.strip_prefix("global using ").unwrap_or(path).trim();
                    let p = p.strip_prefix("global::").unwrap_or(p);
                    if p.starts_with("static ") {
                        continue;
                    }
                    if imp.alias.is_empty() {
                        names.wildcards.push(p.to_string());
                    } else {
                        names
                            .singles
                            .insert(imp.alias.clone(), Target::Path(dotted(p)));
                    }
                }
                ("scala", "scala-package") => names.namespaces = vec![path.to_string()],
                ("scala", "import") => names.scala_import(path),
                ("php", "package") => {
                    if names.namespaces.is_empty() {
                        names.namespaces.push(dotted(path));
                    }
                }
                ("php", "use") => {
                    let alias = if imp.alias.is_empty() {
                        last_segment(path)
                    } else {
                        imp.alias.as_str()
                    };
                    names
                        .singles
                        .insert(alias.to_string(), Target::Path(dotted(path)));
                }
                ("typescript" | "javascript" | "python", "from-import") => {
                    // The Python plugin joins `from m import a, b as c`
                    // into one alias list.
                    for item in imp.alias.split(',') {
                        let (orig, local) = split_alias(item);
                        if local == "*" {
                            names.wildcards.push(path.to_string());
                        } else if !local.is_empty() && orig != "default" {
                            names.singles.insert(
                                local.to_string(),
                                Target::Module {
                                    spec: path.to_string(),
                                    name: Some(orig.to_string()),
                                },
                            );
                        }
                    }
                }
                (
                    "typescript" | "javascript" | "python" | "dart" | "solidity",
                    "import",
                ) => {
                    if f.language == "python" {
                        // `import a, b as c`: path and alias are parallel,
                        // comma-joined lists.
                        let paths: Vec<&str> = path.split(',').map(str::trim).collect();
                        let aliases: Vec<&str> =
                            imp.alias.split(',').map(str::trim).collect();
                        for (i, p) in paths.iter().enumerate() {
                            match aliases.get(i).copied().unwrap_or("") {
                                "" => names.plain_modules.push(p.to_string()),
                                a => {
                                    names.singles.insert(
                                        a.to_string(),
                                        Target::Module {
                                            spec: p.to_string(),
                                            name: None,
                                        },
                                    );
                                }
                            }
                        }
                        continue;
                    }
                    let alias = imp.alias.trim();
                    if !alias.is_empty() {
                        names.singles.insert(
                            alias.to_string(),
                            Target::Module {
                                spec: path.to_string(),
                                name: None,
                            },
                        );
                    } else if matches!(f.language.as_str(), "dart" | "solidity") {
                        names.wildcards.push(path.to_string());
                    }
                }
                _ => {}
            }
        }
        names
    }

    /// `import a.Shape`, `import b._`, `import a.{Outer, X => Y, _}`,
    /// Scala 3 `import b.*` and `import a.X as Y`.
    fn scala_import(&mut self, path: &str) {
        let path: String = path.split_whitespace().collect::<Vec<_>>().join(" ");
        if let (Some(open), Some(close)) = (path.find(".{"), path.rfind('}')) {
            let prefix = &path[..open];
            for item in path[open + 2..close].split(',') {
                let item = item.trim();
                let (orig, local) = match item.split_once("=>") {
                    Some((o, l)) => (o.trim(), l.trim()),
                    None => split_alias(item),
                };
                if orig == "_" || orig == "*" {
                    self.wildcards.push(prefix.to_string());
                } else if !orig.is_empty() && local != "_" && orig != "given" {
                    self.singles.insert(
                        local.to_string(),
                        Target::Path(format!("{prefix}.{orig}")),
                    );
                }
            }
            return;
        }
        if let Some(pkg) = path.strip_suffix("._").or_else(|| path.strip_suffix(".*")) {
            self.wildcards.push(pkg.to_string());
            return;
        }
        let (orig, local) = split_alias(&path);
        self.singles.insert(
            last_segment(local).to_string(),
            Target::Path(orig.to_string()),
        );
    }

    /// The namespace `owner` (a dotted key) is declared in: the longest
    /// of the file's namespaces it starts with. Groovy records none, so
    /// its package is the run of segments before the first type-like one.
    fn namespace_of(&self, owner: &str) -> String {
        if self.language == "groovy" {
            let segs: Vec<&str> = owner.split('.').collect();
            let n = segs
                .iter()
                .position(|s| cgg_core::looks_like_type_name(s))
                .unwrap_or(0);
            return segs[..n].join(".");
        }
        self.namespaces
            .iter()
            .filter(|ns| owner.starts_with(&format!("{ns}.")))
            .max_by_key(|ns| ns.len())
            .cloned()
            .unwrap_or_default()
    }
}

/// One declared class: its key, and its bases as written with the file
/// they were written in.
struct RawBases {
    language: String,
    key: String,
    namespace: String,
    file: usize,
    written: Vec<String>,
}

/// Per-language tables.
#[derive(Default)]
struct LangTable {
    declared: HashSet<String>,
    by_stem: HashMap<String, Vec<String>>,
    bases: HashMap<String, Vec<String>>,
}

/// One Python base, resolved by declaration identity.
#[derive(Clone, Debug, PartialEq, Eq)]
enum PyBase {
    /// A class this tree declares.
    Declared(String),
    /// A written name the tree does not declare. It ends the exact
    /// part of a linearization; the name itself is kept.
    External(String),
    /// A base expression that names no type (`class C(make_base())`).
    /// Kept as the position where the hierarchy goes blind.
    Opaque,
}

impl PyBase {
    fn label(&self) -> &str {
        match self {
            PyBase::Declared(k) | PyBase::External(k) => k,
            PyBase::Opaque => cgg_core::PY_OPAQUE_BASE,
        }
    }
}

/// Every class the tree declares, keyed by where it is declared, with
/// its bases resolved to keys.
pub(crate) struct QualifiedHierarchy {
    langs: HashMap<String, LangTable>,
    /// (file, class qualified name as written) -> the class key.
    class_keys: HashMap<(FileId, String), String>,
    /// (file, def start) -> the key of the def's owner class.
    def_keys: HashMap<(FileId, u32), String>,
    /// Java/C#: (file, def start) -> the resolved bases a method record
    /// carries beyond its class's (a Java anonymous class body's).
    method_bases: HashMap<(FileId, u32), Vec<String>>,
    #[allow(clippy::type_complexity)]
    memo: RefCell<HashMap<String, HashMap<String, Rc<Vec<String>>>>>,
    /// Python: class key -> its bases in written order, resolved by
    /// declaration identity. Built for every class; the C3 pass over it
    /// ([`QualifiedHierarchy::python_mros`]) is lazy.
    python_bases: BTreeMap<String, Vec<PyBase>>,
    #[allow(clippy::type_complexity)]
    python_mros: RefCell<Option<Rc<BTreeMap<String, Rc<Vec<String>>>>>>,
}

/// The key of a class or def owner, from the qualified name the plugin
/// gave it. `None` when it does not look like a type.
fn owner_key(
    names: &FileNames,
    owner: &str,
    scala_package: Option<&str>,
) -> Option<String> {
    let owner = owner.split(['<', '[', '(']).next().unwrap_or(owner).trim();
    if owner.is_empty() {
        return None;
    }
    let key = match space(&names.language) {
        Space::Bare => type_stem(owner).to_string(),
        Space::Dotted => {
            let path = dotted(owner);
            match names.language.as_str() {
                "scala" => {
                    let pkg = scala_package
                        .map(str::to_string)
                        .or_else(|| names.namespaces.first().cloned())
                        .unwrap_or_default();
                    if pkg.is_empty() || path.starts_with(&format!("{pkg}.")) {
                        path
                    } else {
                        format!("{pkg}.{path}")
                    }
                }
                "php" => match names.namespaces.first() {
                    Some(ns) if !path.starts_with(&format!("{ns}.")) => {
                        format!("{ns}.{path}")
                    }
                    _ => path,
                },
                "csharp" if !names.file_namespace.is_empty() => {
                    format!("{}.{path}", names.file_namespace)
                }
                _ => path,
            }
        }
        Space::Module => {
            let path = dotted(owner);
            let path = path
                .strip_prefix(names.qn_prefix.as_str())
                .unwrap_or(&path)
                .to_string();
            format!("{}#{path}", names.idx)
        }
    };
    cgg_core::looks_like_type_name(key_stem(&key)).then_some(key)
}

/// The bare class name of a key.
pub(crate) fn key_stem(key: &str) -> &str {
    key.rsplit(['.', '#']).next().unwrap_or(key)
}

/// A key's owner path, without a module key's file.
fn key_path(key: &str) -> &str {
    key.split_once('#').map_or(key, |(_, p)| p)
}

/// Enclosing scopes of a dotted path, longest first: `a.B.C` yields
/// `a.B`, then `a`.
fn enclosing(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('.').rev().map(move |(i, _)| &path[..i])
}

/// Files of the tree, indexed for module-specifier lookup.
#[derive(Default)]
struct ModuleIndex {
    /// (language, path without extension) -> files.
    exact: HashMap<(String, String), Vec<usize>>,
    /// (language, last path segment without extension) -> (file, path).
    by_last: HashMap<(String, String), Vec<(usize, String)>>,
}

const MODULE_EXTENSIONS: &[&str] = &[
    ".d.ts", ".tsx", ".ts", ".mts", ".cts", ".jsx", ".js", ".mjs", ".cjs", ".dart",
    ".sol", ".py", ".pyi",
];

fn strip_ext(p: &str) -> &str {
    for e in MODULE_EXTENSIONS {
        if let Some(s) = p.strip_suffix(e) {
            return s;
        }
    }
    p
}

fn parent_dir(p: &str) -> &str {
    p.rfind('/').map_or("", |i| &p[..i])
}

/// `a/./b/../c` -> `a/c`.
fn normalize(p: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let absolute = p.starts_with('/');
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if out.last().is_some_and(|s| *s != "..") {
                    out.pop();
                } else if !absolute {
                    out.push("..");
                }
            }
            s => out.push(s),
        }
    }
    let joined = out.join("/");
    if absolute {
        format!("/{joined}")
    } else {
        joined
    }
}

impl ModuleIndex {
    fn add(&mut self, language: &str, idx: usize, path: &str) {
        let stem = strip_ext(path).to_string();
        let last = stem.rsplit('/').next().unwrap_or(&stem).to_string();
        self.exact
            .entry((language.to_string(), stem.clone()))
            .or_default()
            .push(idx);
        self.by_last
            .entry((language.to_string(), last))
            .or_default()
            .push((idx, stem));
    }

    fn exact(&self, language: &str, target: &str, out: &mut Vec<usize>) {
        if let Some(v) = self.exact.get(&(language.to_string(), target.to_string())) {
            out.extend(v);
        }
    }

    fn suffix(&self, language: &str, target: &str, out: &mut Vec<usize>) {
        let target = target.trim_matches('/');
        if target.is_empty() {
            return;
        }
        let last = target.rsplit('/').next().unwrap_or(target);
        if let Some(v) = self.by_last.get(&(language.to_string(), last.to_string())) {
            for (i, p) in v {
                if p == target || p.ends_with(&format!("/{target}")) {
                    out.push(*i);
                }
            }
        }
    }

    /// The files a module specifier written in `from` can name.
    fn files(&self, language: &str, from: &str, spec: &str) -> Vec<usize> {
        let spec = spec.trim().trim_matches(['"', '\'']);
        let mut out = Vec::new();
        if language == "python" {
            let dots = spec.chars().take_while(|c| *c == '.').count();
            let rest = spec[dots..].replace('.', "/");
            if dots > 0 {
                let mut base = parent_dir(from);
                for _ in 1..dots {
                    base = parent_dir(base);
                }
                let target = normalize(&if rest.is_empty() {
                    base.to_string()
                } else if base.is_empty() {
                    rest
                } else {
                    format!("{base}/{rest}")
                });
                self.exact(language, &target, &mut out);
                self.exact(language, &format!("{target}/__init__"), &mut out);
            } else {
                self.suffix(language, &rest, &mut out);
                self.suffix(language, &format!("{rest}/__init__"), &mut out);
            }
        } else {
            let spec = match spec.strip_prefix("package:") {
                // `package:app/a/shape.dart`: the path below the package.
                Some(rest) => rest.split_once('/').map_or(rest, |(_, p)| p),
                None => spec,
            };
            if spec.starts_with("./")
                || spec.starts_with("../")
                || spec == "."
                || spec == ".."
            {
                let target = normalize(&format!("{}/{spec}", parent_dir(from)));
                let target = strip_ext(&target);
                self.exact(language, target, &mut out);
                self.exact(language, &format!("{target}/index"), &mut out);
            } else {
                let s = spec
                    .trim_start_matches("@/")
                    .trim_start_matches("~/")
                    .trim_start_matches('/');
                let s = strip_ext(s);
                self.suffix(language, s, &mut out);
                self.suffix(language, &format!("{s}/index"), &mut out);
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// What resolving one base found.
enum Res {
    /// These declared classes.
    Found(Vec<String>),
    /// A type the tree does not declare.
    External,
    /// Nothing this module can place.
    Unresolved,
}

struct Ctx<'a> {
    table: &'a LangTable,
    modules: &'a ModuleIndex,
    /// The previous pass's bases, for inherited member types.
    prev: &'a HashMap<String, Vec<String>>,
}

impl Ctx<'_> {
    fn declared(&self, key: &str) -> bool {
        self.table.declared.contains(key)
    }

    fn ancestors(&self, key: &str) -> Vec<String> {
        walk(key, self.prev)
    }

    /// `prefix` names a type; complete it with `rest`, through the type's
    /// inherited member types if it does not declare `rest` itself.
    fn finish(&self, prefix: &str, rest: &[&str]) -> Option<String> {
        if rest.is_empty() {
            return self.declared(prefix).then(|| prefix.to_string());
        }
        let tail = rest.join(".");
        let full = format!("{prefix}.{tail}");
        if self.declared(&full) {
            return Some(full);
        }
        self.ancestors(prefix)
            .into_iter()
            .map(|a| format!("{a}.{tail}"))
            .find(|k| self.declared(k))
    }

    fn resolve_dotted(
        &self,
        names: &FileNames,
        owner: &str,
        ns: &str,
        written: &str,
    ) -> Res {
        let w = written.trim();
        let (absolute, w) = if let Some(r) = w.strip_prefix("global::") {
            (true, r)
        } else if let Some(r) = w.strip_prefix("::") {
            (true, r)
        } else if let Some(r) = w.strip_prefix('\\') {
            (true, r)
        } else if let Some(r) = w.strip_prefix("_root_.") {
            (true, r)
        } else {
            (false, w)
        };
        let w = dotted(w);
        let segs: Vec<&str> = w.split('.').map(str::trim).collect();
        if segs.iter().any(|s| s.is_empty()) {
            return Res::Unresolved;
        }
        if absolute {
            return if self.declared(&w) {
                Res::Found(vec![w])
            } else {
                Res::External
            };
        }
        let (head, rest) = (segs[0], &segs[1..]);
        let lang = names.language.as_str();
        // 1. Enclosing types, innermost first, and the member types they
        //    inherit. A class's own header sees its enclosing scopes, not
        //    its own members.
        for p in enclosing(owner).filter(|p| p.len() > ns.len()) {
            let k = format!("{p}.{head}");
            if self.declared(&k) {
                return self.found_or_unresolved(self.finish(&k, rest));
            }
            for a in self.ancestors(p) {
                let k = format!("{a}.{head}");
                if self.declared(&k) {
                    return self.found_or_unresolved(self.finish(&k, rest));
                }
            }
        }
        // 2. A single-name import.
        if let Some(Target::Path(t)) = names.singles.get(head) {
            if self.declared(t) {
                return self.found_or_unresolved(self.finish(t, rest));
            }
            let full = std::iter::once(t.as_str())
                .chain(rest.iter().copied())
                .collect::<Vec<_>>()
                .join(".");
            return if self.declared(&full) {
                Res::Found(vec![full])
            } else {
                Res::External
            };
        }
        // 3. The namespace: its own (Java, Kotlin, Groovy, Scala, PHP), or
        //    it and each enclosing one out to the global namespace (C#).
        let mut spaces: Vec<&str> = vec![ns];
        if lang == "csharp" {
            spaces.extend(enclosing(ns));
            if !ns.is_empty() {
                spaces.push("");
            }
        }
        for p in spaces {
            let k = if p.is_empty() {
                head.to_string()
            } else {
                format!("{p}.{head}")
            };
            if self.declared(&k) {
                return self.found_or_unresolved(self.finish(&k, rest));
            }
            if !rest.is_empty() {
                let k = if p.is_empty() {
                    w.clone()
                } else {
                    format!("{p}.{w}")
                };
                if self.declared(&k) {
                    return Res::Found(vec![k]);
                }
            }
        }
        // 4. On-demand imports: one that declares the name.
        let mut hits = names
            .wildcards
            .iter()
            .map(|p| format!("{p}.{head}"))
            .filter(|k| self.declared(k));
        if let Some(first) = hits.next() {
            if hits.next().is_some() {
                return Res::Unresolved;
            }
            return self.found_or_unresolved(self.finish(&first, rest));
        }
        // 5. Ruby's top level.
        if lang == "ruby" && self.declared(head) {
            return self.found_or_unresolved(self.finish(head, rest));
        }
        // 6. A fully qualified name.
        if rest.is_empty() {
            return Res::Unresolved;
        }
        if self.declared(&w) {
            return Res::Found(vec![w]);
        }
        if !cgg_core::looks_like_type_name(head) && lang != "ruby" {
            // A package path the tree does not declare.
            return Res::External;
        }
        Res::Unresolved
    }

    fn found_or_unresolved(&self, k: Option<String>) -> Res {
        match k {
            Some(k) => Res::Found(vec![k]),
            None => Res::Unresolved,
        }
    }

    fn in_files(&self, files: &[usize], path: &str) -> Vec<String> {
        files
            .iter()
            .map(|g| format!("{g}#{path}"))
            .filter(|k| self.declared(k))
            .collect()
    }

    fn resolve_module(&self, names: &FileNames, owner: &str, written: &str) -> Res {
        let w = dotted(written);
        let segs: Vec<&str> = w.split('.').map(str::trim).collect();
        if segs.iter().any(|s| s.is_empty()) {
            return Res::Unresolved;
        }
        let lang = names.language.as_str();
        let found = |v: Vec<String>| {
            if v.is_empty() {
                None
            } else {
                Some(Res::Found(v))
            }
        };
        // 1. The file itself, innermost scope first.
        let path = key_path(owner);
        for p in enclosing(path).chain(std::iter::once("")) {
            let k = if p.is_empty() {
                format!("{}#{w}", names.idx)
            } else {
                format!("{}#{p}.{w}", names.idx)
            };
            if self.declared(&k) {
                return Res::Found(vec![k]);
            }
        }
        let (head, rest) = (segs[0], &segs[1..]);
        let files = |spec: &str| self.modules.files(lang, &names.path, spec);
        // 2. An imported name, or a module imported under a name.
        match names.singles.get(head) {
            Some(Target::Module {
                spec,
                name: Some(orig),
            }) => {
                let tail = std::iter::once(orig.as_str())
                    .chain(rest.iter().copied())
                    .collect::<Vec<_>>()
                    .join(".");
                if let Some(r) = found(self.in_files(&files(spec), &tail)) {
                    return r;
                }
                // Python `from pkg import mod`: a submodule.
                if lang == "python" && !rest.is_empty() {
                    let sub = if spec.ends_with('.') {
                        format!("{spec}{orig}")
                    } else {
                        format!("{spec}.{orig}")
                    };
                    if let Some(r) = found(self.in_files(&files(&sub), &rest.join("."))) {
                        return r;
                    }
                }
                return Res::Unresolved;
            }
            Some(Target::Module { spec, name: None }) if !rest.is_empty() => {
                return found(self.in_files(&files(spec), &rest.join(".")))
                    .unwrap_or(Res::Unresolved);
            }
            _ => {}
        }
        // 3. Python `import a.b` then `a.b.X`.
        for m in &names.plain_modules {
            if let Some(tail) = w.strip_prefix(&format!("{m}.")) {
                if let Some(r) = found(self.in_files(&files(m), tail)) {
                    return r;
                }
            }
        }
        // 4. Modules imported whole.
        let mut all = Vec::new();
        for spec in &names.wildcards {
            all.extend(self.in_files(&files(spec), &w));
        }
        all.sort();
        all.dedup();
        found(all).unwrap_or(Res::Unresolved)
    }

    /// Resolve one Python base of `owner` by declaration identity.
    /// Python is module-space only: the file's scopes, single-name
    /// imports (aliases included), plain module imports and star
    /// imports — never a bare-name fallback. An unplaceable name is an
    /// outside type; two placeable ones are ambiguous and go opaque.
    fn resolve_python(&self, names: &FileNames, owner: &str, written: &str) -> PyBase {
        let written = written.trim();
        if written.is_empty() || written == cgg_core::PY_OPAQUE_BASE {
            return PyBase::Opaque;
        }
        let clean = written
            .split(['<', '[', '('])
            .next()
            .unwrap_or(written)
            .trim();
        let stem = clean.rsplit('.').next().unwrap_or(clean).trim();
        if stem.is_empty() {
            return PyBase::Opaque;
        }
        let mut hit = match self.resolve_module(names, owner, clean) {
            Res::Found(v) => v,
            Res::External | Res::Unresolved => Vec::new(),
        };
        hit.sort();
        hit.dedup();
        if hit.len() > 1 {
            PyBase::Opaque
        } else {
            match hit.pop() {
                Some(k) => PyBase::Declared(k),
                None => PyBase::External(stem.to_string()),
            }
        }
    }

    /// Resolve `written`, a base of `owner`, to declared keys. The empty
    /// list means the base names no class of the tree.
    fn resolve(
        &self,
        names: &FileNames,
        owner: &str,
        ns: &str,
        written: &str,
        strict_java: bool,
    ) -> Vec<String> {
        let stem = type_stem(written);
        if !crate::dispatch::is_inheritable_base(stem) {
            return Vec::new();
        }
        let clean = written
            .split(['<', '[', '('])
            .next()
            .unwrap_or(written)
            .trim();
        let clean = clean.trim_end_matches('?').trim();
        let res = match space(&names.language) {
            Space::Bare => return vec![stem.to_string()],
            Space::Dotted => self.resolve_dotted(names, owner, ns, clean),
            Space::Module => self.resolve_module(names, owner, clean),
        };
        let mut out = match res {
            Res::Found(v) => v,
            Res::External => Vec::new(),
            Res::Unresolved => {
                // Java: a simple name nothing in view declares is a type
                // outside the tree (`java.lang`, an on-demand import of a
                // library package). Not an anonymous class body's base: it
                // may be a member type the enclosing anonymous class
                // inherits (`new SurfaceProducer() {…}` inside
                // `new TextureRegistry() {…}`), which is not read here.
                let simple = !dotted(clean).contains('.');
                if strict_java && names.language == "java" && simple {
                    return Vec::new();
                }
                self.fallback(&names.language, clean)
            }
        };
        out.retain(|k| k != owner);
        out
    }

    /// Every declared class of the base's bare name; for a qualified
    /// base, those whose path ends with it when there are any.
    fn fallback(&self, language: &str, written: &str) -> Vec<String> {
        let w = dotted(written);
        let all = self
            .table
            .by_stem
            .get(type_stem(&w))
            .cloned()
            .unwrap_or_default();
        if space(language) == Space::Dotted && w.contains('.') {
            let suffix = format!(".{w}");
            let narrowed: Vec<String> = all
                .iter()
                .filter(|k| **k == w || k.ends_with(&suffix))
                .cloned()
                .collect();
            if !narrowed.is_empty() {
                return narrowed;
            }
        }
        all
    }
}

/// Ancestors of `start` over `bases`, breadth first, bounded (depth 8)
/// and cycle-safe, without `start` itself.
fn walk(start: &str, bases: &HashMap<String, Vec<String>>) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    let mut frontier: Vec<String> = bases.get(start).cloned().unwrap_or_default();
    for _ in 0..8 {
        if frontier.is_empty() {
            break;
        }
        let mut next = Vec::new();
        for t in frontier {
            if t == start || !seen.insert(t.clone()) {
                continue;
            }
            if let Some(parents) = bases.get(&t) {
                next.extend(parents.iter().cloned());
            }
            out.push(t);
        }
        frontier = next;
    }
    out
}

// Bound work on generated hierarchies. An incomplete MRO supplies no edges.
const MAX_PYTHON_MRO: usize = 256;

/// C3 merge of already-linearized sequences and the direct base list.
/// `None` when no head is a valid candidate (an inconsistent order).
fn c3_merge(mut seqs: Vec<&[String]>) -> Option<Vec<String>> {
    let mut out = Vec::new();
    loop {
        seqs.retain(|s| !s.is_empty());
        if seqs.is_empty() {
            return Some(out);
        }
        let mut pick = None;
        'candidates: for s in &seqs {
            let head = &s[0];
            if seqs.iter().any(|t| t[1..].contains(head)) {
                continue 'candidates;
            }
            pick = Some(head);
            break;
        }
        let pick = pick?;
        for s in &mut seqs {
            if s.first() == Some(pick) {
                *s = &s[1..];
            }
        }
        if out.len() >= MAX_PYTHON_MRO - 1 {
            return None;
        }
        out.push(pick.clone());
    }
}

fn python_mro_of(
    key: &str,
    own: &[PyBase],
    known: &BTreeMap<String, Rc<Vec<String>>>,
) -> Option<Rc<Vec<String>>> {
    if own.len() >= MAX_PYTHON_MRO {
        return None;
    }
    let direct: Vec<_> = own.iter().map(|b| b.label().to_owned()).collect();
    let mut seen = HashSet::new();
    let mut seqs = Vec::with_capacity(own.len() + 1);
    for (base, label) in own.iter().zip(&direct) {
        if !seen.insert(label) {
            return None;
        }
        seqs.push(match base {
            PyBase::Declared(k) => known.get(k)?.as_slice(),
            _ => std::slice::from_ref(label),
        });
    }
    seqs.push(&direct);
    let mut out = vec![key.to_owned()];
    out.extend(c3_merge(seqs)?);
    Some(Rc::new(out))
}

impl QualifiedHierarchy {
    pub(crate) fn build(facts: &[FileFacts]) -> Self {
        Self::build_from(facts.iter())
    }

    pub(super) fn build_from<'a>(facts: impl Iterator<Item = &'a FileFacts>) -> Self {
        let mut langs: HashMap<String, LangTable> = HashMap::new();
        let mut def_keys: HashMap<(FileId, u32), String> = HashMap::new();
        let mut class_keys: HashMap<(FileId, String), String> = HashMap::new();
        let mut modules = ModuleIndex::default();
        let mut raws: Vec<RawBases> = Vec::new();
        // (file index, class key, bases in written order).
        let mut python_raws: Vec<(usize, String, Vec<String>)> = Vec::new();
        // (file, def start, owner key, namespace, file index, bases,
        // whether the class record of the owner writes those bases).
        type MethodRaw = (FileId, u32, String, String, usize, Vec<String>, bool);
        let mut method_raws: Vec<MethodRaw> = Vec::new();
        let mut all_names: Vec<Option<FileNames>> =
            Vec::with_capacity(facts.size_hint().0);

        for (idx, f) in facts.enumerate() {
            if !INHERITANCE_LANGS.contains(&f.language.as_str()) {
                all_names.push(None);
                continue;
            }
            let names = FileNames::of(idx, f);
            if space(&f.language) == Space::Module {
                modules.add(&f.language, idx, &names.path);
            }
            let table = langs.entry(f.language.clone()).or_default();
            let declare = |table: &mut LangTable, key: &str| {
                if table.declared.insert(key.to_string()) {
                    table
                        .by_stem
                        .entry(key_stem(key).to_string())
                        .or_default()
                        .push(key.to_string());
                }
            };
            let exact = CLASS_RECORDS_ARE_EXACT.contains(&f.language.as_str());
            let mut recorded: HashMap<String, &Vec<String>> = HashMap::new();
            for c in &f.classes {
                if let Some(key) = owner_key(&names, &c.class_qn, None) {
                    declare(table, &key);
                    class_keys.insert((f.file, c.class_qn.clone()), key.clone());
                    recorded.insert(key.clone(), &c.base_types);
                    if f.language == "python" {
                        let written = if c.python_bases.is_empty() {
                            c.base_types.clone()
                        } else {
                            c.python_bases.clone()
                        };
                        python_raws.push((idx, key.clone(), written));
                    }
                    raws.push(RawBases {
                        language: f.language.clone(),
                        namespace: names.namespace_of(&key),
                        key,
                        file: idx,
                        written: c.base_types.clone(),
                    });
                }
            }
            // Scala records its types as spans, with their packages.
            let scala_spans: Vec<&cgg_core::TypeSpan> = if f.language == "scala" {
                f.type_spans
                    .iter()
                    .filter(|t| !t.name.is_empty() && t.kind != "anon")
                    .collect()
            } else {
                Vec::new()
            };
            for t in &scala_spans {
                if let Some(key) = owner_key(&names, &t.name, Some(&t.package)) {
                    declare(table, &key);
                    raws.push(RawBases {
                        language: f.language.clone(),
                        namespace: t.package.clone(),
                        key,
                        file: idx,
                        written: t.bases.clone(),
                    });
                }
            }
            for d in &f.definitions {
                let Some((prefix, _)) =
                    crate::names::split_last_segment(&d.qualified_name)
                else {
                    continue;
                };
                let package = if f.language == "scala" {
                    scala_spans
                        .iter()
                        .filter(|t| {
                            t.start_byte <= d.start_byte && d.start_byte < t.end_byte
                        })
                        .min_by_key(|t| t.end_byte - t.start_byte)
                        .map(|t| t.package.as_str())
                } else {
                    None
                };
                let Some(key) = owner_key(&names, prefix, package) else {
                    continue;
                };
                declare(table, &key);
                def_keys.insert((f.file, d.start_byte), key.clone());
                if d.base_types.is_empty() {
                    continue;
                }
                let ns = match package {
                    Some(p) => p.to_string(),
                    None => names.namespace_of(&key),
                };
                if exact {
                    // A body whose bases its owner's class record does not
                    // write is an anonymous class's.
                    let named = recorded.get(&key) == Some(&&d.base_types);
                    method_raws.push((
                        f.file,
                        d.start_byte,
                        key,
                        ns,
                        idx,
                        d.base_types.clone(),
                        named,
                    ));
                } else {
                    raws.push(RawBases {
                        language: f.language.clone(),
                        key,
                        namespace: ns,
                        file: idx,
                        written: d.base_types.clone(),
                    });
                }
            }
            all_names.push(Some(names));
        }

        // Resolve every base; then again with the bases found, so a member
        // type inherited from a superclass (`class Leaf extends Node`,
        // `Node` nested in the enclosing class's base) resolves too.
        let empty: HashMap<String, Vec<String>> = HashMap::new();
        let mut prev: HashMap<String, HashMap<String, Vec<String>>> = HashMap::new();
        for _ in 0..3 {
            let mut next: HashMap<String, HashMap<String, Vec<String>>> = HashMap::new();
            for r in &raws {
                let Some(names) = all_names[r.file].as_ref() else {
                    continue;
                };
                let ctx = Ctx {
                    table: &langs[&r.language],
                    modules: &modules,
                    prev: prev.get(&r.language).unwrap_or(&empty),
                };
                let slot = next
                    .entry(r.language.clone())
                    .or_default()
                    .entry(r.key.clone())
                    .or_default();
                for w in &r.written {
                    for k in ctx.resolve(names, &r.key, &r.namespace, w, true) {
                        if !slot.contains(&k) {
                            slot.push(k);
                        }
                    }
                }
            }
            for m in next.values_mut() {
                for v in m.values_mut() {
                    v.sort();
                }
            }
            let done = next == prev;
            prev = next;
            if done {
                break;
            }
        }
        let mut python_bases: BTreeMap<String, Vec<PyBase>> = BTreeMap::new();
        for (idx, key, written) in python_raws {
            let Some(names) = all_names[idx].as_ref() else {
                continue;
            };
            let ctx = Ctx {
                table: &langs["python"],
                modules: &modules,
                prev: &empty,
            };
            let bases = written
                .iter()
                .map(|w| ctx.resolve_python(names, &key, w))
                .collect();
            python_bases.insert(key, bases);
        }
        let mut method_bases: HashMap<(FileId, u32), Vec<String>> = HashMap::new();
        for (file, start, key, ns, idx, written, named) in method_raws {
            let Some(names) = all_names[idx].as_ref() else {
                continue;
            };
            let ctx = Ctx {
                table: &langs[&names.language],
                modules: &modules,
                prev: prev.get(&names.language).unwrap_or(&empty),
            };
            let mut v: Vec<String> = Vec::new();
            for w in &written {
                for k in ctx.resolve(names, &key, &ns, w, named) {
                    if !v.contains(&k) {
                        v.push(k);
                    }
                }
            }
            if !v.is_empty() {
                method_bases.insert((file, start), v);
            }
        }
        for (lang, table) in langs.iter_mut() {
            if let Some(b) = prev.remove(lang) {
                table.bases = b;
            }
            for v in table.by_stem.values_mut() {
                v.sort();
            }
        }
        QualifiedHierarchy {
            langs,
            class_keys,
            def_keys,
            method_bases,
            memo: RefCell::default(),
            python_bases,
            python_mros: RefCell::default(),
        }
    }

    /// The key of the class declared at `(file, qualified name)`.
    pub(crate) fn class_key(&self, file: FileId, owner: &str) -> Option<&str> {
        self.class_keys
            .get(&(file, owner.to_string()))
            .map(String::as_str)
    }

    /// The key of the class owning the definition at `(file, start)`.
    pub(crate) fn def_key(&self, file: FileId, start: u32) -> Option<&str> {
        self.def_keys.get(&(file, start)).map(String::as_str)
    }

    /// Python: each declared class's C3 linearization, by declaration
    /// identity and in iteration-stable key order, with the class itself
    /// first. Computed on first call and memoized.
    ///
    /// An outside base stays as a terminal label and an unplaceable base
    /// expression as [`cgg_core::PY_OPAQUE_BASE`], so everything before
    /// the first of either is exact. A class whose base order is
    /// inconsistent or cyclic, or which repeats a base, has no entry; so
    /// does a class descending from one, because its own linearization
    /// is then unknowable.
    pub(crate) fn python_mros(&self) -> Rc<BTreeMap<String, Rc<Vec<String>>>> {
        if let Some(mros) = self.python_mros.borrow().as_ref() {
            return mros.clone();
        }
        let mut mros = BTreeMap::new();
        let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
        let mut pending = HashMap::new();
        let mut ready = Vec::new();
        for (key, bases) in &self.python_bases {
            let mut count = 0usize;
            for base in bases {
                if let PyBase::Declared(k) = base {
                    children.entry(k).or_default().push(key);
                    count += 1;
                }
            }
            if count == 0 {
                ready.push(key.as_str());
            } else {
                pending.insert(key.as_str(), count);
            }
        }
        // Only a successfully linearized parent releases its children.
        // Cycles and children of an inconsistent class never become ready.
        while let Some(key) = ready.pop() {
            if let Some(mro) = python_mro_of(key, &self.python_bases[key], &mros) {
                mros.insert(key.to_owned(), mro);
                for child in children.remove(key).into_iter().flatten() {
                    let remaining = pending.get_mut(child).unwrap();
                    *remaining -= 1;
                    if *remaining == 0 {
                        ready.push(child);
                    }
                }
            }
        }
        let mros = Rc::new(mros);
        *self.python_mros.borrow_mut() = Some(mros.clone());
        mros
    }

    /// Whether the tree declares the class `key`.
    #[cfg(test)]
    pub(crate) fn declares(&self, language: &str, key: &str) -> bool {
        self.langs
            .get(language)
            .is_some_and(|t| t.declared.contains(key))
    }

    /// The ancestors of the class `key`, breadth first, bounded and
    /// cycle-safe.
    pub(crate) fn ancestors(&self, language: &str, key: &str) -> Rc<Vec<String>> {
        if let Some(v) = self.memo.borrow().get(language).and_then(|m| m.get(key)) {
            return v.clone();
        }
        let v = Rc::new(
            self.langs
                .get(language)
                .map(|t| walk(key, &t.bases))
                .unwrap_or_default(),
        );
        self.memo
            .borrow_mut()
            .entry(language.to_string())
            .or_default()
            .insert(key.to_string(), v.clone());
        v
    }

    /// The bases a method record names beyond its class's (a Java
    /// anonymous class body's), each followed by its own ancestors.
    pub(crate) fn method_ancestors(
        &self,
        language: &str,
        file: FileId,
        start: u32,
    ) -> Vec<String> {
        let Some(bases) = self.method_bases.get(&(file, start)) else {
            return Vec::new();
        };
        let mut out: Vec<String> = Vec::new();
        for b in bases {
            if !out.contains(b) {
                out.push(b.clone());
            }
            for a in self.ancestors(language, b).iter() {
                if !out.contains(a) {
                    out.push(a.clone());
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cgg_core::{ClassDecl, ImportRecord};

    /// One module: `(path, classes)` where a class is `(name, written
    /// bases)`. A base of `"?"` goes only in the raw `python_bases`.
    fn module(idx: u32, path: &str, classes: &[(&str, &[&str])]) -> FileFacts {
        let stem = path.rsplit('/').next().unwrap().trim_end_matches(".py");
        let mut f = FileFacts::new(FileId::new(idx), path.into(), "python");
        f.packages.push(stem.into());
        for (name, bases) in classes {
            let written: Vec<String> = bases.iter().map(|b| b.to_string()).collect();
            f.classes.push(ClassDecl {
                class_qn: format!("{stem}.{name}"),
                base_types: written
                    .iter()
                    .filter(|b| b.as_str() != cgg_core::PY_OPAQUE_BASE)
                    .cloned()
                    .collect(),
                python_bases: written,
                line: 1,
            });
        }
        f
    }

    fn star(f: &mut FileFacts, path: &str) {
        f.imports.push(ImportRecord {
            kind: "from-import".into(),
            path: path.into(),
            alias: "*".into(),
            site_line: 1,
            site_byte: 0,
            scope: None,
        });
    }

    fn key(idx: u32, path: &str) -> String {
        format!("{idx}#{path}")
    }

    fn mro(facts: &[FileFacts], idx: u32, path: &str) -> Option<Vec<String>> {
        QualifiedHierarchy::build(facts)
            .python_mros()
            .get(&key(idx, path))
            .map(|m| (**m).clone())
    }

    #[test]
    fn c3_orders_a_diamond_and_keeps_an_external_tail() {
        let mut facts = vec![
            module(0, "pkg/m.py", &[("A", &[]), ("B", &["A"]), ("C", &["A"])]),
            module(
                1,
                "pkg/n.py",
                &[
                    ("D", &["B", "C"]),
                    ("E", &["B", "absent.Missing"]),
                    ("F", &["B", "?"]),
                ],
            ),
        ];
        star(&mut facts[1], ".m");
        assert_eq!(
            mro(&facts, 1, "D").unwrap(),
            [key(1, "D"), key(0, "B"), key(0, "C"), key(0, "A")]
        );
        // Everything before the outside base is the sound prefix.
        assert_eq!(
            mro(&facts, 1, "E").unwrap(),
            [key(1, "E"), key(0, "B"), key(0, "A"), "Missing".into()]
        );
        // An unplaceable expression keeps its position the same way.
        assert_eq!(
            mro(&facts, 1, "F").unwrap(),
            [key(1, "F"), key(0, "B"), key(0, "A"), "?".into()]
        );
    }

    #[test]
    fn a_relative_star_import_resolves_and_an_alias_binds_its_source() {
        let mut mods = vec![
            module(0, "pkg/base.py", &[("Base", &[])]),
            module(1, "pkg/mod.py", &[("Sub", &["Base"]), ("Alias", &["B"])]),
        ];
        star(&mut mods[1], ".base");
        mods[1].imports.push(ImportRecord {
            kind: "from-import".into(),
            path: ".base".into(),
            alias: "Base as B".into(),
            site_line: 1,
            site_byte: 0,
            scope: None,
        });
        assert_eq!(
            mro(&mods, 1, "Sub").unwrap(),
            [key(1, "Sub"), key(0, "Base")]
        );
        assert_eq!(
            mro(&mods, 1, "Alias").unwrap(),
            [key(1, "Alias"), key(0, "Base")]
        );
    }

    #[test]
    fn one_from_import_record_binding_several_names_binds_each() {
        let mut mods = vec![
            module(0, "pkg/base.py", &[("A", &[]), ("B", &[])]),
            module(1, "pkg/mod.py", &[("C", &["A", "B"])]),
        ];
        mods[1].imports.push(ImportRecord {
            kind: "from-import".into(),
            path: ".base".into(),
            alias: "A, B".into(),
            site_line: 1,
            site_byte: 0,
            scope: None,
        });
        assert_eq!(
            mro(&mods, 1, "C").unwrap(),
            [key(1, "C"), key(0, "A"), key(0, "B")]
        );
    }

    #[test]
    fn a_plain_module_import_reaches_through_its_dotted_base() {
        let mut mods = vec![
            module(0, "pkg/one.py", &[("Base", &[])]),
            module(1, "pkg/two.py", &[("Other", &[])]),
            module(2, "pkg/mod.py", &[("C", &["pkg.one.Base", "t.Other"])]),
        ];
        mods[2].imports.push(ImportRecord {
            kind: "import".into(),
            path: "pkg.one,two".into(),
            alias: ",t".into(),
            site_line: 1,
            site_byte: 0,
            scope: None,
        });
        assert_eq!(
            mro(&mods, 2, "C").unwrap(),
            [key(2, "C"), key(0, "Base"), key(1, "Other")]
        );
    }

    #[test]
    fn a_bare_name_is_not_matched_across_modules() {
        let facts = [
            module(0, "pkg/a.py", &[("Base", &[])]),
            module(1, "pkg/b.py", &[("Base", &[])]),
            module(2, "pkg/c.py", &[("C", &["Base"])]),
        ];
        // No import: neither declared `Base` is the base.
        assert_eq!(mro(&facts, 2, "C").unwrap(), [key(2, "C"), "Base".into()]);
    }

    #[test]
    fn two_star_imports_naming_one_class_are_ambiguous() {
        let mut mods = vec![
            module(0, "pkg/a.py", &[("Base", &[])]),
            module(1, "pkg/b.py", &[("Base", &[])]),
            module(2, "pkg/c.py", &[("Base", &[])]),
            module(3, "pkg/d.py", &[("Sub", &["Base"]), ("Deep", &["Sub"])]),
        ];
        star(&mut mods[3], ".a");
        star(&mut mods[3], ".c");
        assert_eq!(mro(&mods, 3, "Sub").unwrap(), [key(3, "Sub"), "?".into()]);
        // A descendant of an ambiguous class is ambiguous too.
        assert_eq!(
            mro(&mods, 3, "Deep").unwrap(),
            [key(3, "Deep"), key(3, "Sub"), "?".into()]
        );
    }

    #[test]
    fn cyclic_and_inconsistent_orders_have_no_entry() {
        let facts = [
            module(0, "pkg/m.py", &[("A", &["B"]), ("B", &["A"])]),
            module(
                1,
                "pkg/n.py",
                &[
                    ("X", &["A2", "B2"]),
                    ("Y", &["B2", "A2"]),
                    ("Z", &["X", "Y"]),
                ],
            ),
        ];
        let h = QualifiedHierarchy::build(&facts);
        let mros = h.python_mros();
        for path in ["m.A", "m.B", "n.Z"] {
            let k = key(if path.starts_with("m.") { 0 } else { 1 }, path);
            assert!(!mros.contains_key(&k), "{path} linearized");
        }
        // The two parents themselves are linearizable.
        assert!(mro(&facts, 1, "X").is_some());
        assert!(mro(&facts, 1, "Y").is_some());
    }

    #[test]
    fn repeated_base_and_self_base_are_rejected() {
        let facts = [module(
            0,
            "pkg/m.py",
            &[("A", &[]), ("B", &["A", "A"]), ("S", &["S"])],
        )];
        let h = QualifiedHierarchy::build(&facts);
        let mros = h.python_mros();
        assert_eq!((*mros[&key(0, "A")]).clone(), [key(0, "A")]);
        assert!(!mros.contains_key(&key(0, "B")));
        assert!(!mros.contains_key(&key(0, "S")));
    }

    #[test]
    fn overlong_mro_is_not_used_as_a_partial_receiver() {
        let mut facts = module(0, "chain.py", &[("C0", &[])]);
        for i in 1..=MAX_PYTHON_MRO + 1 {
            let base = format!("C{}", i - 1);
            facts.classes.push(ClassDecl {
                class_qn: format!("chain.C{i}"),
                base_types: vec![base.clone()],
                python_bases: vec![base],
                line: 1,
            });
        }
        let mros = QualifiedHierarchy::build(&[facts]).python_mros();
        assert_eq!(mros.len(), MAX_PYTHON_MRO);
        assert_eq!(
            mros[&key(0, &format!("C{}", MAX_PYTHON_MRO - 1))].len(),
            MAX_PYTHON_MRO
        );
    }
}
