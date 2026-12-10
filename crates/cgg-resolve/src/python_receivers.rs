//! Narrow an existing name-only fan-out, never bind a new edge. A receiver
//! contract denotes a family, not an exact class: a subclass can inherit
//! the called method from a sibling base in its C3 order.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use cgg_core::{FileFacts, FileId, facts::PyReceiverExpr as Expr};

use crate::{class_scope::QualifiedHierarchy, modules::ModuleIndex};

type Mros = BTreeMap<String, Rc<Vec<String>>>;
type Members<'a, T> = HashMap<(&'a str, &'a str), T>;

struct Names<'a> {
    module: &'a str,
    imports: HashMap<&'a str, Option<String>>,
    star: bool,
}

impl<'a> Names<'a> {
    fn new(f: &'a FileFacts, modules: &ModuleIndex<'_>) -> Self {
        let mut imports = HashMap::new();
        let mut star = false;
        for i in &f.imports {
            // A function-local import is not evidence at an arbitrary site
            // in the file. A competing binding invalidates the spelling.
            let mut bind = |name: &'a str, path: Option<String>| {
                let abs = path.filter(|_| i.scope.is_none());
                imports
                    .entry(name)
                    .and_modify(|p| {
                        if *p != abs {
                            *p = None;
                        }
                    })
                    .or_insert(abs);
            };
            match i.kind.as_str() {
                "from-import" => {
                    let module = modules.py_abs(f.file, &i.path);
                    for item in i.alias.split(',').map(str::trim) {
                        let (orig, name) =
                            item.split_once(" as ").unwrap_or((item, item));
                        if orig == "*" {
                            star = true;
                        } else {
                            bind(name, module.as_ref().map(|m| format!("{m}.{orig}")));
                        }
                    }
                }
                "import" => {
                    for (path, alias) in i.path.split(',').zip(i.alias.split(',')) {
                        let head = path.split('.').next().unwrap_or(path);
                        if alias.is_empty() {
                            bind(head, Some(head.to_owned()));
                        } else {
                            bind(alias, Some(path.to_owned()));
                        }
                    }
                }
                _ => {}
            }
        }
        Self {
            module: f.packages.first().map_or("", String::as_str),
            imports,
            star,
        }
    }
}

pub(super) struct Index<'a> {
    names: HashMap<FileId, Names<'a>>,
    sites: HashMap<(FileId, u32, &'a str), Option<&'a Expr>>,
    // No global bare-name index. A qualified name shared across files is
    // ambiguous; neither file supplies a constraint in that case.
    classes: HashMap<&'a str, Option<&'a str>>,
    origins: HashMap<&'a str, FileId>,
    fields: Members<'a, Vec<&'a Expr>>,
    methods: Members<'a, &'a str>,
    returns: HashMap<&'a str, (FileId, Vec<&'a str>)>,
    mros: &'a Mros,
    receivers: HashMap<&'a str, Vec<&'a [String]>>,
    // A class that occurs alongside an unplaceable base might provide a
    // method on a receiver whose relationship is hidden by that base.
    uncertain_owners: HashSet<&'a str>,
}

impl<'a> Index<'a> {
    pub(super) fn new(
        files: &'a [FileFacts],
        modules: &ModuleIndex<'_>,
        hierarchy: &'a QualifiedHierarchy,
        mros: &'a Mros,
    ) -> Self {
        let mut index = Self {
            names: HashMap::new(),
            sites: HashMap::new(),
            classes: HashMap::new(),
            origins: HashMap::new(),
            fields: HashMap::new(),
            methods: HashMap::new(),
            returns: HashMap::new(),
            mros,
            receivers: HashMap::new(),
            uncertain_owners: HashSet::new(),
        };
        for f in files.iter().filter(|f| f.language == "python") {
            index.names.insert(f.file, Names::new(f, modules));
            for class in &f.classes {
                if let Some(key) = hierarchy.class_key(f.file, &class.class_qn) {
                    index
                        .classes
                        .entry(&class.class_qn)
                        .and_modify(|v| *v = None)
                        .or_insert(Some(key));
                    index.origins.insert(key, f.file);
                }
            }
            for def in &f.definitions {
                if let Some(owner) = hierarchy.def_key(f.file, def.start_byte) {
                    index
                        .methods
                        .insert((owner, &def.simple_name), &def.qualified_name);
                }
            }
            let Some(facts) = &f.python_receivers else {
                continue;
            };
            for (byte, name, expr) in &facts.sites {
                index
                    .sites
                    .entry((f.file, *byte, name))
                    .and_modify(|v| {
                        if *v != Some(expr) {
                            *v = None;
                        }
                    })
                    .or_insert(Some(expr));
            }
            for (class, name, expr) in &facts.fields {
                if let Some(key) = hierarchy.class_key(f.file, class) {
                    index.fields.entry((key, name)).or_default().push(expr);
                }
            }
            for (qn, ann) in &facts.returns {
                let (file, anns) = index
                    .returns
                    .entry(qn)
                    .or_insert_with(|| (f.file, Vec::new()));
                if *file != f.file {
                    anns.clear();
                    anns.push("");
                }
                if !anns.contains(&ann.as_str()) {
                    anns.push(ann);
                }
            }
        }
        for order in mros.values() {
            let opaque = order.iter().any(|k| k == cgg_core::PY_OPAQUE_BASE);
            for base in order.iter().filter(|k| mros.contains_key(*k)) {
                index.receivers.entry(base).or_default().push(order);
                if opaque {
                    index.uncertain_owners.insert(base);
                }
            }
        }
        index
    }

    /// Resolve the spelling in its declaration's module, not the caller's.
    fn name(&self, file: FileId, name: &str) -> Option<String> {
        let names = self.names.get(&file)?;
        if names.star {
            return None;
        }
        let (head, tail) = name.split_once('.').unwrap_or((name, ""));
        let local = format!("{}.{name}", names.module);
        let declared = self.classes.contains_key(local.as_str())
            || self.returns.contains_key(local.as_str());
        if let Some(abs) = names.imports.get(head) {
            if declared {
                return None;
            }
            let abs = abs.as_ref()?;
            return Some(if tail.is_empty() {
                abs.clone()
            } else {
                format!("{abs}.{tail}")
            });
        }
        if declared {
            return Some(local);
        }
        matches!(name, "list" | "tuple").then(|| format!("builtins.{name}"))
    }

    pub(super) fn bounds(
        &self,
        file: FileId,
        byte: u32,
        name: &str,
    ) -> Option<HashSet<&'a str>> {
        let expr = self.sites.get(&(file, byte, name))?.as_ref()?;
        let mut out = HashSet::new();
        self.eval(file, expr, &[], &mut 128, &mut out)?;
        // Protocols can be implemented without inheriting from them. A
        // dynamic base also leaves the receiver's nominal family open.
        (!out.is_empty()
            && out.iter().all(|k| {
                self.mros[*k]
                    .iter()
                    .all(|base| base != "Protocol" && base != cgg_core::PY_OPAQUE_BASE)
            }))
        .then_some(out)
    }

    pub(super) fn compatible(&self, bounds: &HashSet<&str>, owner: Option<&str>) -> bool {
        let Some(owner) = owner else { return true };
        !self.mros.contains_key(owner)
            || self.uncertain_owners.contains(owner)
            || bounds.iter().any(|b| {
                self.receivers.get(b).is_some_and(|orders| {
                    orders.iter().any(|o| o.iter().any(|k| k == owner))
                })
            })
    }

    fn eval(
        &self,
        file: FileId,
        expr: &Expr,
        path: &[Projection],
        budget: &mut u16,
        out: &mut HashSet<&'a str>,
    ) -> Option<()> {
        *budget = budget.checked_sub(1)?;
        match expr {
            Expr::Unknown => None,
            Expr::Annotation(s) => self.annotation(file, s, path, budget, out),
            Expr::SelfClass(qn) if path.is_empty() => {
                let key = (*self.classes.get(qn.as_str())?)?;
                self.mros.get(key)?;
                out.insert(key);
                Some(())
            }
            Expr::SelfClass(_) => None,
            Expr::Call(name) => {
                self.return_types(&self.name(file, name)?, path, budget, out)
            }
            Expr::Item(inner) | Expr::Slot(inner, _) => {
                let mut p = path.to_vec();
                p.push(match expr {
                    Expr::Slot(_, i) => Projection::Slot(*i),
                    _ => Projection::Item,
                });
                self.eval(file, inner, &p, budget, out)
            }
            Expr::Union(arms) => arms
                .iter()
                .try_for_each(|e| self.eval(file, e, path, budget, out)),
            Expr::Method(inner, name) | Expr::Field(inner, name) => {
                let mut owners = HashSet::new();
                self.eval(file, inner, &[], budget, &mut owners)?;
                let field = matches!(expr, Expr::Field(..));
                let mut visited = HashSet::new();
                for order in owners.iter().flat_map(|key| &self.receivers[key]) {
                    // An override with no usable contract invalidates the
                    // proof; don't look past it to an annotated ancestor.
                    let mut found = false;
                    for base in *order {
                        let &decl = self.origins.get(base.as_str())?;
                        let slot = (base.as_str(), name.as_str());
                        let method = self.methods.get(&slot);
                        let attrs = self.fields.get(&slot);
                        if method.is_none() && attrs.is_none() {
                            continue;
                        }
                        if visited.insert(base) {
                            if field && method.is_none() {
                                for e in attrs? {
                                    self.eval(decl, e, path, budget, out)?;
                                }
                            } else if !field && attrs.is_none() {
                                self.return_types(method?, path, budget, out)?;
                            } else {
                                return None;
                            }
                        }
                        found = true;
                        break;
                    }
                    if !found {
                        return None;
                    }
                }
                Some(())
            }
        }
    }

    fn return_types(
        &self,
        qn: &str,
        path: &[Projection],
        budget: &mut u16,
        out: &mut HashSet<&'a str>,
    ) -> Option<()> {
        let (file, anns) = self.returns.get(qn)?;
        anns.iter()
            .try_for_each(|ann| self.annotation(*file, ann, path, budget, out))
    }

    fn annotation(
        &self,
        file: FileId,
        s: &str,
        path: &[Projection],
        budget: &mut u16,
        out: &mut HashSet<&'a str>,
    ) -> Option<()> {
        *budget = budget.checked_sub(1)?;
        let s = s.trim();
        let s = s
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .or_else(|| s.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
            .unwrap_or(s)
            .trim();
        let mut arms = parts(s, '|');
        let first = arms.next()?;
        if let Some(second) = arms.next() {
            return [first, second]
                .into_iter()
                .chain(arms)
                .try_for_each(|a| self.annotation(file, a, path, budget, out));
        }
        // None cannot provide an in-tree method, unlike an unknown arm.
        if s == "None" {
            return Some(());
        }
        let (head, args) = match s.split_once('[') {
            Some((h, rest)) => (h.trim(), Some(rest.strip_suffix(']')?)),
            None => (s, None),
        };
        let qn = self.name(file, head)?;
        if matches!(
            qn.as_str(),
            "typing.Union"
                | "typing.Optional"
                | "typing_extensions.Union"
                | "typing_extensions.Optional"
        ) {
            return parts(args?, ',')
                .try_for_each(|a| self.annotation(file, a, path, budget, out));
        }
        let Some((projection, rest)) = path.split_last() else {
            let key = (*self.classes.get(qn.as_str())?)?;
            self.mros.get(key)?;
            out.insert(key);
            return Some(());
        };
        let items: Vec<_> = parts(args?, ',').collect();
        match (projection, qn.as_str()) {
            (
                Projection::Item,
                "builtins.list"
                | "typing.List"
                | "typing.Sequence"
                | "collections.abc.Sequence",
            ) if items.len() == 1 => self.annotation(file, items[0], rest, budget, out),
            (Projection::Slot(i), "builtins.tuple" | "typing.Tuple")
                if !items.contains(&"...") =>
            {
                self.annotation(file, items.get(*i)?, rest, budget, out)
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
enum Projection {
    Item,
    Slot(usize),
}

/// Split a type union or argument list only at the outer nesting level.
fn parts(s: &str, separator: char) -> impl Iterator<Item = &str> {
    let mut depth = 0usize;
    s.split(move |c| match c {
        '[' | '(' => {
            depth += 1;
            false
        }
        ']' | ')' => {
            depth = depth.saturating_sub(1);
            false
        }
        c => depth == 0 && c == separator,
    })
    .map(str::trim)
}
