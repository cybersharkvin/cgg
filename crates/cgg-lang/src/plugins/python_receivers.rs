//! Symbolic receiver provenance for Python method calls.
//!
//! A bare method name like `to_info_dict` is defined on many unrelated
//! classes, so a resolver that only has the name fans the call out over
//! all of them. This pass records the little the source actually
//! states about a receiver — a parameter annotation, `self` in a
//! method, an annotated field, a call whose callee has a declared
//! return type — so the fanout can be pruned to the classes the value
//! can hold.
//!
//! The pass is deliberately conservative. An expression is built only
//! from annotations and exact local provenance; anything else (a
//! rebinding to an unknown call, a mutation through an unknown method,
//! an escape, an ambiguous destructure) becomes [`PyReceiverExpr::Unknown`]
//! (or drops the site), and a consumer keeps the fanout for it. Facts
//! never rely on a property read: they are the same whether or not the
//! property-edge pass ran.

use std::collections::{BTreeSet, HashMap};
use std::{cell::RefCell, rc::Rc};

use cgg_core::facts::{PyReceiverExpr, PythonReceiverFacts};
use tree_sitter::Node;

/// Maximum wrapper depth of a symbolic expression. A field's evidence
/// can itself be a hop, but beyond this the expression is stale enough
/// that the one-hop consumer would not resolve it anyway.
const MAX_DEPTH: u8 = 8;
/// Total wrapper nodes one symbolic fact may hold. `x = x.p` repeated
/// would otherwise grow without bound; past this the fact abstains.
const MAX_NODES: usize = 32;

pub(crate) fn extract(
    root: Node<'_>,
    source: &[u8],
    module: &str,
) -> Option<Box<PythonReceiverFacts>> {
    let mut walker = Walker {
        source,
        scopes: vec![Scope::new(ScopeKind::Module, module.to_string())],
        module_aliases: HashMap::new(),
        fields: HashMap::new(),
        returns: Vec::new(),
        sites: Vec::new(),
    };
    walker.prebind(root);
    walker.walk(root);
    let mut facts = PythonReceiverFacts {
        sites: walker.sites,
        fields: Vec::new(),
        returns: Vec::new(),
    };
    let mut fields: Vec<_> = walker.fields.into_iter().collect();
    fields.sort_by(|a, b| a.0.cmp(&b.0));
    facts.fields = fields
        .into_iter()
        .map(|((class, field), (_, evidence))| (class, field, evidence))
        .collect();
    facts.returns = finalize_returns(walker.returns);
    if facts.sites.is_empty() && facts.fields.is_empty() && facts.returns.is_empty() {
        None
    } else {
        Some(Box::new(facts))
    }
}

/// Every named callable gets a return entry so a subclass override with
/// no annotation blocks the base's inherited lookup instead of being
/// invisible. `""` means "declared nothing usable"; a duplicate or
/// overload set with any such member emits only `""` (a later typed
/// definition must not lend its annotation to an untyped sibling).
fn finalize_returns(
    entries: Vec<(String, Option<String>, bool)>,
) -> Vec<(String, String)> {
    let mut grouped: HashMap<String, (u32, bool, bool, Vec<String>)> = HashMap::new();
    for (qn, annotation, overloaded) in entries {
        let group = grouped.entry(qn).or_default();
        group.0 += 1;
        group.1 |= overloaded;
        group.2 |= annotation.is_none();
        if let Some(a) = annotation {
            group.3.push(a);
        }
    }
    let mut out = Vec::new();
    for (qn, (count, overloaded, missing, annotations)) in grouped {
        if missing && (count > 1 || overloaded) || annotations.is_empty() {
            out.push((qn, String::new()));
        } else {
            out.extend(annotations.into_iter().map(|a| (qn.clone(), a)));
        }
    }
    out.sort();
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScopeKind {
    Module,
    Function,
    Class,
    Comprehension,
}

#[derive(Clone, PartialEq)]
enum Value {
    Expr(PyReceiverExpr),
    /// A bare callable name held as a value (`x = helper`): calling the
    /// variable is the call, using the variable as a receiver is not.
    Callable(String),
    /// May-elements of one list object. Aliases and branch snapshots
    /// share its identity: an append in a loop can contribute an element
    /// even when that loop also has a zero-iteration path.
    List(Rc<RefCell<Vec<PyReceiverExpr>>>),
    Unknown,
}

struct Scope {
    kind: ScopeKind,
    name: String,
    env: HashMap<String, Value>,
    /// The `self`/`cls` parameter of a method and the class qualified
    /// name it binds, for field writes.
    receiver: Option<(String, String)>,
    /// Names this scope binds more than once (or binds and also takes as
    /// a parameter): a use may see a different value depending on where
    /// execution reached, so the entry point state abstains.
    rebound: BTreeSet<String>,
    /// Every name with at least one assignment in this scope. A
    /// parameter in here is rebound by the body even if only once.
    assigned: BTreeSet<String>,
}

impl Scope {
    fn new(kind: ScopeKind, name: String) -> Self {
        Scope {
            kind,
            name,
            env: HashMap::new(),
            receiver: None,
            rebound: BTreeSet::new(),
            assigned: BTreeSet::new(),
        }
    }
}

struct Walker<'a> {
    source: &'a [u8],
    scopes: Vec<Scope>,
    /// Local alias of an imported module: `import x as y` binds `y`,
    /// `from . import x` binds `x`. The value is the imported path.
    module_aliases: HashMap<String, String>,
    /// (class QN, field) -> (priority, evidence). A declared annotation
    /// (priority 3) is the contract; an assignment (1) fills a gap.
    fields: HashMap<(String, String), (u8, PyReceiverExpr)>,
    /// (callable QN, return annotation if any, is an @overload stub).
    returns: Vec<(String, Option<String>, bool)>,
    sites: Vec<(u32, String, PyReceiverExpr)>,
}

impl<'a> Walker<'a> {
    fn text(&self, node: Node<'_>) -> &'a str {
        node.utf8_text(self.source).unwrap_or("")
    }

    fn qn(&self) -> String {
        self.scopes
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>()
            .join(".")
    }

    fn scope(&mut self) -> &mut Scope {
        self.scopes.last_mut().expect("scope stack")
    }

    fn bind(&mut self, name: &str, value: Value) {
        self.scope().env.insert(name.to_string(), value);
    }

    fn bind_node(&mut self, node: Node<'_>, value: Value) {
        let name = self.text(node).to_string();
        self.bind(&name, value);
    }

    fn class_qn(&self) -> Option<String> {
        let index = self
            .scopes
            .iter()
            .rposition(|s| s.kind == ScopeKind::Class)?;
        Some(
            self.scopes[..=index]
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>()
                .join("."),
        )
    }

    fn receiver(&self) -> Option<&(String, String)> {
        self.scopes.iter().rev().find_map(|s| s.receiver.as_ref())
    }

    fn lookup(&self, name: &str) -> Option<&Value> {
        self.scopes
            .iter()
            .rev()
            .filter(|s| s.kind != ScopeKind::Class)
            .find_map(|s| s.env.get(name))
    }

    /// Look through a dotted chain to a module alias. `x.y.z` is
    /// module-qualified only when `x` is an import that the innermost
    /// function has not rebound.
    fn module_prefix(&self, object: Node<'_>) -> bool {
        let text = self.text(object);
        let Some(first) = text.split('.').next() else {
            return false;
        };
        self.module_aliases.contains_key(first) && self.lookup(first).is_none()
    }

    // ------------------------------------------------------------------
    // Binding collection
    // ------------------------------------------------------------------

    /// Bind, ahead of the walk, every name the scope itself introduces:
    /// local functions/classes to their exact qualified name and every
    /// other bound name to `Unknown`. This keeps a later call or
    /// annotation from resolving through an outer alias or parameter
    /// that the local binding shadows.
    fn prebind(&mut self, node: Node<'_>) {
        let mut defs: BTreeSet<String> = BTreeSet::new();
        let mut assigned: HashMap<String, u32> = HashMap::new();
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            self.collect_bindings(child, &mut defs, &mut assigned);
        }
        // A lexical `def`/`class` is not the module-level callable of the
        // same name, so only a module-scope definition becomes a bare
        // [`PyReceiverExpr::Call`]; every other definition is unknown.
        if self
            .scopes
            .last()
            .is_some_and(|s| s.kind != ScopeKind::Module)
        {
            for name in &defs {
                *assigned.entry(name.clone()).or_default() += 1;
            }
        } else {
            for name in &defs {
                if !assigned.contains_key(name) {
                    self.scope()
                        .env
                        .insert(name.clone(), Value::Callable(name.clone()));
                }
            }
        }
        self.scope().assigned = assigned.keys().cloned().collect();
        self.scope().rebound = assigned
            .iter()
            .filter(|(_, count)| **count > 1)
            .map(|(name, _)| name.clone())
            .collect();
        for (name, _) in assigned {
            self.scope().env.entry(name).or_insert(Value::Unknown);
        }
    }

    fn collect_bindings(
        &mut self,
        node: Node<'_>,
        defs: &mut BTreeSet<String>,
        assigned: &mut HashMap<String, u32>,
    ) {
        match node.kind() {
            "function_definition" => {
                if let Some(name) = node.child_by_field_name("name") {
                    let n = self.text(name);
                    defs.insert(n.to_string());
                }
                return;
            }
            "class_definition" => {
                if let Some(name) = node.child_by_field_name("name") {
                    let n = self.text(name);
                    defs.insert(n.to_string());
                }
                return;
            }
            "lambda" => return,
            "assignment" | "augmented_assignment" => {
                if let Some(left) = node.child_by_field_name("left") {
                    self.collect_targets(left, assigned);
                }
            }
            "named_expression" => {
                if let Some(name) = node.child_by_field_name("name") {
                    self.collect_targets(name, assigned);
                }
            }
            "for_statement" | "for_in_clause" => {
                if let Some(left) = node.child_by_field_name("left") {
                    self.collect_targets(left, assigned);
                }
            }
            "except_clause" => {
                if let Some(alias) = node.child_by_field_name("alias") {
                    self.collect_targets(alias, assigned);
                }
            }
            "as_pattern" => {
                if let Some(alias) = node.child_by_field_name("alias") {
                    self.collect_targets(alias, assigned);
                }
            }
            "case_clause" => {
                // Any identifier under a case pattern may bind a
                // capture. Marking class references unknown too only
                // loses a name, never invents one.
                let mut cursor = node.walk();
                for pattern in node.named_children(&mut cursor) {
                    if pattern.kind() == "case_pattern" {
                        self.collect_all_identifiers(pattern, assigned);
                    }
                }
            }
            _ => {}
        }
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            self.collect_bindings(child, defs, assigned);
        }
    }

    fn collect_all_identifiers(
        &mut self,
        node: Node<'_>,
        out: &mut HashMap<String, u32>,
    ) {
        if node.kind() == "identifier" {
            *out.entry(self.text(node).to_string()).or_default() += 1;
            return;
        }
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            self.collect_all_identifiers(child, out);
        }
    }

    fn collect_targets(&mut self, pat: Node<'_>, out: &mut HashMap<String, u32>) {
        match pat.kind() {
            "identifier" | "keyword_identifier" => {
                *out.entry(self.text(pat).to_string()).or_default() += 1;
            }
            "tuple_pattern"
            | "list_pattern"
            | "pattern_list"
            | "list_splat_pattern"
            | "dictionary_splat_pattern" => {
                let mut cursor = pat.walk();
                for child in pat.named_children(&mut cursor) {
                    self.collect_targets(child, out);
                }
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------------
    // Walk
    // ------------------------------------------------------------------

    fn walk(&mut self, node: Node<'_>) {
        match node.kind() {
            "module" => self.walk_children(node),
            "decorated_definition" => self.walk_children(node),
            "class_definition" => self.class(node),
            "function_definition" => self.function(node),
            "lambda" => self.lambda(node),
            "assignment" => self.assignment(node),
            "augmented_assignment" => self.augmented(node),
            "for_statement" => self.for_statement(node),
            "while_statement" | "if_statement" | "match_statement" | "try_statement" => {
                self.branching(node)
            }
            "list_comprehension"
            | "set_comprehension"
            | "dictionary_comprehension"
            | "generator_expression" => self.comprehension(node),
            "call" => self.call(node),
            "import_statement" | "import_from_statement" => self.imports(node),
            "with_item" | "as_pattern" => self.with_item(node),
            "except_clause" => self.except_clause(node),
            "named_expression" => self.named_expression(node),
            "delete_statement" => {
                if let Some(first) = node.named_child(0) {
                    self.invalidate(first);
                }
                self.walk_children(node);
            }
            _ => self.walk_children(node),
        }
    }

    fn walk_children(&mut self, node: Node<'_>) {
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

    fn snapshot(&self) -> HashMap<String, Value> {
        self.scopes
            .last()
            .map(|s| s.env.clone())
            .unwrap_or_default()
    }

    /// A name whose value differs after a construct that may not run (or
    /// ran more than once) can no longer be proven at its start value.
    /// Branch-local names were pre-bound `Unknown`; they stay that way.
    fn settle(&mut self, before: &HashMap<String, Value>) {
        let Some(scope) = self.scopes.last_mut() else {
            return;
        };
        for (name, value) in &mut scope.env {
            let unchanged = match (before.get(name), &*value) {
                (Some(Value::List(a)), Value::List(b)) => Rc::ptr_eq(a, b),
                (old, now) => old == Some(now),
            };
            if !unchanged {
                *value = Value::Unknown;
            }
        }
    }

    fn branching(&mut self, node: Node<'_>) {
        let before = self.snapshot();
        let mut writes = HashMap::new();
        self.collect_bindings(node, &mut BTreeSet::new(), &mut writes);
        if node.kind() == "while_statement" {
            // A prior iteration may have changed these bindings. A
            // dominating assignment in the body can establish them again.
            for name in writes.keys() {
                self.bind(name, Value::Unknown);
            }
        }
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            if matches!(
                child.kind(),
                "elif_clause"
                    | "else_clause"
                    | "except_clause"
                    | "finally_clause"
                    | "case_clause"
            ) {
                self.scope().env.clone_from(&before);
                for name in writes.keys() {
                    self.bind(name, Value::Unknown);
                }
            }
            self.walk(child);
        }
        self.settle(&before);
        for name in writes.keys() {
            self.bind(name, Value::Unknown);
        }
    }

    fn class(&mut self, node: Node<'_>) {
        let name = node
            .child_by_field_name("name")
            .map(|n| self.text(n).to_string())
            .unwrap_or_default();
        self.scopes.push(Scope::new(ScopeKind::Class, name.clone()));
        if let Some(body) = node.child_by_field_name("body") {
            self.prebind(body);
            self.walk(body);
        }
        self.scopes.pop();
    }

    fn function(&mut self, node: Node<'_>) {
        let name = node
            .child_by_field_name("name")
            .map(|n| self.text(n).to_string())
            .unwrap_or_default();
        let qn = format!("{}.{}", self.qn(), name);
        let overloaded = self.is_overload(node);
        let class_body = self
            .scopes
            .last()
            .is_some_and(|s| s.kind == ScopeKind::Class);
        let is_static = class_body && self.has_decorator(node, "staticmethod");
        let is_class = class_body && self.has_decorator(node, "classmethod");

        let mut scope = Scope::new(ScopeKind::Function, name);
        if class_body && !is_static {
            let receiver_name = first_parameter_name(node, self.source).unwrap_or("self");
            scope.receiver = self.class_qn().map(|c| (receiver_name.to_string(), c));
        }
        self.scopes.push(scope);
        if let Some(body) = node.child_by_field_name("body") {
            self.prebind(body);
        }
        self.bind_parameters(node, is_static, is_class);
        let annotation = node
            .child_by_field_name("return_type")
            .map(|ret| self.text(ret).to_string())
            .filter(|text| !text.is_empty());
        self.returns.push((qn.clone(), annotation, overloaded));
        if let Some(body) = node.child_by_field_name("body") {
            self.walk(body);
        }
        self.scopes.pop();
    }

    fn lambda(&mut self, node: Node<'_>) {
        self.scopes
            .push(Scope::new(ScopeKind::Function, String::new()));
        if let Some(params) = node.child_by_field_name("parameters") {
            self.bind_parameter_nodes(params, false, false);
        }
        if let Some(body) = node.child_by_field_name("body") {
            self.walk(body);
        }
        self.scopes.pop();
    }

    fn bind_parameters(&mut self, node: Node<'_>, is_static: bool, is_class: bool) {
        if let Some(params) = node.child_by_field_name("parameters") {
            self.bind_parameter_nodes(params, is_static, is_class);
        }
    }

    fn bind_parameter_nodes(
        &mut self,
        params: Node<'_>,
        _is_static: bool,
        _is_class: bool,
    ) {
        let receiver = self.receiver().cloned();
        let mut cursor = params.walk();
        for param in params.named_children(&mut cursor) {
            match param.kind() {
                "identifier" | "keyword_identifier" => {
                    let name = self.text(param).to_string();
                    let value = match &receiver {
                        Some((r, class)) if r == &name => {
                            Value::Expr(PyReceiverExpr::SelfClass(class.clone()))
                        }
                        _ => Value::Unknown,
                    };
                    let value = if self.scope().assigned.contains(&name) {
                        Value::Unknown
                    } else {
                        value
                    };
                    self.bind(&name, value);
                }
                "typed_parameter" | "typed_default_parameter" => {
                    let Some(name_node) = param.named_child(0) else {
                        continue;
                    };
                    let name = self.text(name_node).to_string();
                    let value = match param.child_by_field_name("type") {
                        Some(t) if !self.text(t).is_empty() => Value::Expr(
                            PyReceiverExpr::Annotation(self.text(t).to_string()),
                        ),
                        _ => Value::Unknown,
                    };
                    let value = if self.scope().assigned.contains(&name) {
                        Value::Unknown
                    } else {
                        value
                    };
                    self.bind(&name, value);
                }
                "default_parameter" => {
                    if let Some(name) = param.child_by_field_name("name") {
                        self.bind_node(name, Value::Unknown);
                    }
                }
                "list_splat_pattern" | "dictionary_splat_pattern" => {
                    if let Some(name) = param.named_child(0) {
                        self.bind_node(name, Value::Unknown);
                    }
                }
                "tuple_pattern" => {}
                _ => {}
            }
        }
    }

    fn is_overload(&self, node: Node<'_>) -> bool {
        self.has_decorator(node, "overload")
    }

    fn has_decorator(&self, node: Node<'_>, name: &str) -> bool {
        let Some(parent) = node.parent() else {
            return false;
        };
        if parent.kind() != "decorated_definition" {
            return false;
        }
        let mut cursor = parent.walk();
        for child in parent.named_children(&mut cursor) {
            if child.kind() != "decorator" {
                continue;
            }
            let text = self.text(child).trim_start_matches('@');
            if text.rsplit('.').next() == Some(name) {
                return true;
            }
        }
        false
    }

    fn imports(&mut self, node: Node<'_>) {
        let from = node.kind() == "import_from_statement";
        let module = if from {
            node.child_by_field_name("module_name")
                .map(|n| self.text(n).to_string())
                .unwrap_or_default()
        } else {
            String::new()
        };
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            match child.kind() {
                "aliased_import" => {
                    let Some(name) = child.child_by_field_name("name") else {
                        continue;
                    };
                    let Some(alias) = child.child_by_field_name("alias") else {
                        continue;
                    };
                    let local = self.text(alias).to_string();
                    let path = if from {
                        format!("{module}.{}", self.text(name))
                    } else {
                        self.text(name).to_string()
                    };
                    self.module_aliases.insert(local, path);
                }
                "dotted_name" | "identifier" if !from => {
                    let path = self.text(child).to_string();
                    let Some(first) = path.split('.').next() else {
                        continue;
                    };
                    self.module_aliases.insert(first.to_string(), path);
                }
                "dotted_name" | "identifier" => {
                    let local = self.text(child).to_string();
                    let path = format!("{module}.{local}");
                    self.module_aliases.insert(local, path);
                }
                _ => {}
            }
        }
    }

    fn with_item(&mut self, node: Node<'_>) {
        let value = node
            .child_by_field_name("value")
            .or_else(|| node.named_child(0));
        if let Some(value) = value {
            let evidence = self.expr(value);
            self.walk(value);
            if let Some(alias) = node.child_by_field_name("alias") {
                self.bind_value(alias, evidence);
                self.walk(alias);
            }
        }
    }

    fn except_clause(&mut self, node: Node<'_>) {
        if let Some(alias) = node.child_by_field_name("alias") {
            self.bind_node(alias, Value::Unknown);
        }
        self.walk_children(node);
    }

    fn named_expression(&mut self, node: Node<'_>) {
        let value = node.child_by_field_name("value");
        let evidence = value.and_then(|v| self.expr(v));
        if let Some(value) = value {
            self.walk(value);
        }
        if let Some(name) = node.child_by_field_name("name") {
            self.bind_value(name, evidence);
        }
    }

    fn assignment(&mut self, node: Node<'_>) {
        let Some(left) = node.child_by_field_name("left") else {
            self.walk_children(node);
            return;
        };
        let right = node.child_by_field_name("right");
        let annotation = node
            .child_by_field_name("type")
            .map(|t| self.text(t).to_string());
        if let Some(annotation) = annotation {
            self.bind_annotated(left, annotation);
            if right.is_none() {
                self.walk(left);
                return;
            }
        }
        if let Some(right) = right {
            self.walk(right);
        }
        self.walk(left);
        let evidence = right.and_then(|r| self.expr(r));
        self.bind_assigned(left, right, evidence);
    }

    fn augmented(&mut self, node: Node<'_>) {
        if let Some(right) = node.child_by_field_name("right") {
            self.walk(right);
        }
        if let Some(left) = node.child_by_field_name("left") {
            self.walk(left);
            self.invalidate(left);
        }
    }

    fn for_statement(&mut self, node: Node<'_>) {
        let Some(right) = node.child_by_field_name("right") else {
            self.walk_children(node);
            return;
        };
        self.walk(right);
        let arity = node
            .child_by_field_name("left")
            .map(|l| pattern_arity(l))
            .unwrap_or(1);
        let before = self.snapshot();
        if let Some(body) = node.child_by_field_name("body") {
            let mut writes = HashMap::new();
            self.collect_bindings(body, &mut BTreeSet::new(), &mut writes);
            for name in writes.keys() {
                self.bind(name, Value::Unknown);
            }
        }
        if let Some(left) = node.child_by_field_name("left") {
            self.bind_iteration(left, right, arity);
        }
        // The body may run zero or many times.
        if let Some(body) = node.child_by_field_name("body") {
            self.walk(body);
        }
        if let Some(alt) = node.child_by_field_name("alternative") {
            self.walk(alt);
        }
        self.settle(&before);
    }

    fn comprehension(&mut self, node: Node<'_>) {
        // Iterator expressions are evaluated in the enclosing scope.
        let mut clauses = Vec::new();
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            if child.kind() == "for_in_clause" {
                if let Some(right) = child.child_by_field_name("right") {
                    self.walk(right);
                }
                clauses.push(child);
            }
        }
        self.scopes
            .push(Scope::new(ScopeKind::Comprehension, String::new()));
        let mut prebound = HashMap::new();
        for clause in &clauses {
            if let Some(left) = clause.child_by_field_name("left") {
                self.collect_targets(left, &mut prebound);
            }
        }
        for name in prebound.into_keys() {
            self.scope().env.insert(name, Value::Unknown);
        }
        for clause in clauses {
            let Some(right) = clause.child_by_field_name("right") else {
                continue;
            };
            let Some(left) = clause.child_by_field_name("left") else {
                continue;
            };
            let arity = pattern_arity(left);
            self.bind_iteration(left, right, arity);
            let mut cursor = clause.walk();
            for child in clause.named_children(&mut cursor) {
                if child.kind() == "if_clause" {
                    self.walk(child);
                }
            }
        }
        if let Some(body) = node.child_by_field_name("body") {
            self.walk(body);
        }
        self.scopes.pop();
    }

    fn call(&mut self, node: Node<'_>) {
        let Some(function) = node.child_by_field_name("function") else {
            self.walk_children(node);
            return;
        };
        if function.kind() == "attribute" {
            if let (Some(object), Some(attribute)) = (
                function.child_by_field_name("object"),
                function.child_by_field_name("attribute"),
            ) {
                let name = self.text(attribute).to_string();
                let is_list = object.kind() == "identifier"
                    && matches!(self.lookup(self.text(object)), Some(Value::List(_)));
                if is_list {
                    if name == "append" {
                        self.append(object, node);
                    } else {
                        self.invalidate(object);
                    }
                }
                if !is_list {
                    if let Some(receiver) = self.expr(object) {
                        if receiver != PyReceiverExpr::Unknown {
                            self.record_site(node, name, bounded(receiver));
                        }
                    }
                }
                self.walk(object);
                if let Some(args) = node.child_by_field_name("arguments") {
                    self.walk_arguments(args);
                }
                return;
            }
        }
        self.walk(function);
        if let Some(args) = node.child_by_field_name("arguments") {
            self.walk_arguments(args);
        }
    }

    fn walk_arguments(&mut self, args: Node<'_>) {
        let mut cursor = args.walk();
        for arg in args.named_children(&mut cursor) {
            // A list passed to a call may be mutated behind our back.
            let value = arg.child_by_field_name("value").unwrap_or(arg);
            if value.kind() == "identifier" {
                if matches!(self.lookup(self.text(value)), Some(Value::List(_))) {
                    self.invalidate(value);
                }
            }
            self.walk(arg);
        }
    }

    fn record_site(&mut self, node: Node<'_>, name: String, receiver: PyReceiverExpr) {
        self.sites.push((node.start_byte() as u32, name, receiver));
    }

    fn append(&mut self, object: Node<'_>, call: Node<'_>) {
        let Some(args) = call.child_by_field_name("arguments") else {
            return;
        };
        let mut cursor = args.walk();
        let Some(arg) = args.named_children(&mut cursor).next() else {
            return;
        };
        let value = arg.child_by_field_name("value").unwrap_or(arg);
        let evidence = self.expr(value).unwrap_or(PyReceiverExpr::Unknown);
        let name = self.text(object).to_string();
        if let Some(Value::List(items)) = self.lookup(&name) {
            let mut items = items.borrow_mut();
            if !items.contains(&PyReceiverExpr::Unknown) && !items.contains(&evidence) {
                if items.len() >= MAX_NODES || evidence == PyReceiverExpr::Unknown {
                    items.clear();
                    items.push(PyReceiverExpr::Unknown);
                } else {
                    items.push(bounded(evidence));
                }
            }
        }
    }

    fn mutable_lookup(&mut self, name: &str) -> Option<&mut Value> {
        self.scopes
            .iter_mut()
            .rev()
            .filter(|s| s.kind != ScopeKind::Class)
            .find_map(|s| s.env.get_mut(name))
    }

    // ------------------------------------------------------------------
    // Binding helpers
    // ------------------------------------------------------------------

    fn bind_annotated(&mut self, left: Node<'_>, annotation: String) {
        if left.kind() == "identifier"
            && self
                .scopes
                .last()
                .is_some_and(|s| s.kind == ScopeKind::Class)
        {
            let field = self.text(left).to_string();
            let Some(class) = self.class_qn() else {
                return;
            };
            self.write_field(
                class,
                field,
                3,
                PyReceiverExpr::Annotation(annotation.clone()),
            );
        }
        if left.kind() == "identifier" {
            let name = self.text(left).to_string();
            let value = if self.scope().rebound.contains(&name) {
                Value::Unknown
            } else {
                Value::Expr(PyReceiverExpr::Annotation(annotation.clone()))
            };
            self.bind(&name, value);
        } else if left.kind() == "attribute" {
            self.field_write(left, 3, PyReceiverExpr::Annotation(annotation));
        }
    }

    fn bind_assigned(
        &mut self,
        left: Node<'_>,
        right: Option<Node<'_>>,
        evidence: Option<PyReceiverExpr>,
    ) {
        let evidence = evidence.map(bounded);
        let class_body = self
            .scopes
            .last()
            .is_some_and(|s| s.kind == ScopeKind::Class);
        match left.kind() {
            "identifier" => {
                let name = self.text(left).to_string();
                if class_body {
                    if let Some(class) = self.class_qn() {
                        self.write_field(
                            class,
                            name.clone(),
                            1,
                            evidence.clone().unwrap_or(PyReceiverExpr::Unknown),
                        );
                    }
                }
                let value = match right {
                    Some(r) if r.kind() == "list" => {
                        Value::List(Rc::new(RefCell::new(self.list_elements(r))))
                    }
                    Some(r) if r.kind() == "identifier" => {
                        match self.lookup(self.text(r)) {
                            Some(Value::List(items)) => Value::List(items.clone()),
                            Some(Value::Callable(c)) => Value::Callable(c.clone()),
                            _ => match evidence {
                                Some(e) => Value::Expr(e),
                                None => Value::Unknown,
                            },
                        }
                    }
                    _ => match evidence {
                        Some(e) => Value::Expr(e),
                        None => Value::Unknown,
                    },
                };
                self.scope().env.insert(name, value);
            }
            "attribute" => {
                if let Some(r) = right
                    && matches!(self.lookup(self.text(r)), Some(Value::List(_)))
                {
                    self.invalidate(r);
                }
                let evidence = evidence.unwrap_or(PyReceiverExpr::Unknown);
                self.field_write(left, 1, evidence);
            }
            "subscript" => self.invalidate(left),
            "tuple_pattern" | "list_pattern" | "pattern_list" => {
                self.destructure(left, right, evidence);
            }
            _ => {}
        }
    }

    fn bind_value(&mut self, target: Node<'_>, evidence: Option<PyReceiverExpr>) {
        let evidence = evidence.map(bounded);
        match target.kind() {
            "identifier" | "keyword_identifier" => {
                let value = evidence.map(Value::Expr).unwrap_or(Value::Unknown);
                self.bind_node(target, value);
            }
            _ => {
                if let Some(e) = evidence {
                    self.destructure(target, None, Some(e));
                }
            }
        }
    }

    fn field_write(&mut self, left: Node<'_>, priority: u8, evidence: PyReceiverExpr) {
        let Some(object) = left.child_by_field_name("object") else {
            return;
        };
        let Some(attribute) = left.child_by_field_name("attribute") else {
            return;
        };
        let Some((receiver, class)) = self.receiver() else {
            return;
        };
        if object.kind() != "identifier" || self.text(object) != receiver {
            return;
        }
        let field = self.text(attribute).to_string();
        self.write_field(class.clone(), field, priority, evidence);
    }

    fn write_field(
        &mut self,
        class: String,
        field: String,
        priority: u8,
        evidence: PyReceiverExpr,
    ) {
        let key = (class, field);
        match self.fields.get_mut(&key) {
            Some((current, existing)) if *current > priority => {}
            Some((current, existing)) if *current == priority => {
                if *existing != evidence {
                    match existing {
                        PyReceiverExpr::Union(items) => {
                            if !items.contains(&evidence) {
                                items.push(evidence);
                            }
                        }
                        _ if priority >= 2 => *existing = PyReceiverExpr::Unknown,
                        _ => {
                            let old =
                                std::mem::replace(existing, PyReceiverExpr::Unknown);
                            *existing = PyReceiverExpr::Union(vec![old, evidence]);
                        }
                    }
                }
            }
            Some((current, existing)) => {
                *current = priority;
                *existing = evidence;
            }
            None => {
                self.fields.insert(key, (priority, evidence));
            }
        }
    }

    fn destructure(
        &mut self,
        pattern: Node<'_>,
        right: Option<Node<'_>>,
        evidence: Option<PyReceiverExpr>,
    ) {
        let mut cursor = pattern.walk();
        let children: Vec<Node<'_>> = pattern.named_children(&mut cursor).collect();
        let from_display = right
            .is_some_and(|r| matches!(r.kind(), "tuple" | "list" | "expression_list"));
        for (index, child) in children.into_iter().enumerate() {
            if matches!(
                child.kind(),
                "list_splat_pattern" | "dictionary_splat_pattern"
            ) {
                if let Some(name) = child.named_child(0) {
                    self.bind_node(name, Value::Unknown);
                }
                continue;
            }
            let element = if from_display {
                right
                    .and_then(|r| r.named_child(index as u32))
                    .and_then(|n| self.expr(n))
            } else {
                evidence
                    .clone()
                    .map(|e| PyReceiverExpr::Slot(Box::new(e), index))
            };
            match child.kind() {
                "identifier" | "keyword_identifier" => {
                    let value = element.map(Value::Expr).unwrap_or(Value::Unknown);
                    self.bind_node(child, value);
                }
                "tuple_pattern" | "list_pattern" | "pattern_list" => {
                    self.destructure(child, None, element);
                }
                _ => {}
            }
        }
    }

    fn bind_iteration(&mut self, pattern: Node<'_>, iter_node: Node<'_>, arity: usize) {
        match pattern.kind() {
            "identifier" | "keyword_identifier" => {
                let value = self
                    .iter_element(iter_node, 0, 1)
                    .map(Value::Expr)
                    .unwrap_or(Value::Unknown);
                self.bind_node(pattern, value);
            }
            "tuple_pattern" | "list_pattern" | "pattern_list" => {
                let mut cursor = pattern.walk();
                let children: Vec<Node<'_>> =
                    pattern.named_children(&mut cursor).collect();
                for (index, child) in children.iter().enumerate() {
                    if matches!(
                        child.kind(),
                        "list_splat_pattern" | "dictionary_splat_pattern"
                    ) {
                        if let Some(name) = child.named_child(0) {
                            self.bind_node(name, Value::Unknown);
                        }
                        continue;
                    }
                    match child.kind() {
                        "identifier" | "keyword_identifier" => {
                            let value = self
                                .iter_element(iter_node, index, arity)
                                .map(Value::Expr)
                                .unwrap_or(Value::Unknown);
                            self.bind_node(*child, value);
                        }
                        "tuple_pattern" | "list_pattern" | "pattern_list" => {
                            let sub = self.iter_element(iter_node, index, arity);
                            self.destructure(*child, None, sub);
                        }
                        _ => {}
                    }
                }
            }
            "list_splat_pattern" | "dictionary_splat_pattern" => {
                if let Some(name) = pattern.named_child(0) {
                    self.bind_node(name, Value::Unknown);
                }
            }
            _ => {}
        }
    }

    /// The type of one position of the values produced by iterating
    /// `iter_node`. Only a local list and a plain value are followed; a
    /// call result is the value itself (its declared return annotation
    /// may project it no further than one `Item`/`Slot`).
    fn iter_element(
        &self,
        iter_node: Node<'_>,
        index: usize,
        arity: usize,
    ) -> Option<PyReceiverExpr> {
        let value = if iter_node.kind() == "identifier" {
            match self.lookup(self.text(iter_node)) {
                Some(Value::List(items)) => {
                    element_union(items.borrow().clone()).map(bounded)
                }
                Some(Value::Expr(e)) => Some(PyReceiverExpr::Item(Box::new(e.clone()))),
                _ => None,
            }
        } else {
            self.expr(iter_node)
                .map(|e| PyReceiverExpr::Item(Box::new(e)))
        }?;
        if arity > 1 {
            Some(PyReceiverExpr::Slot(Box::new(value), index))
        } else {
            Some(value)
        }
    }

    /// Elements of a list display. A spread (`[*items]`) contributes the
    /// element type of the spread value.
    fn list_elements(&self, list: Node<'_>) -> Vec<PyReceiverExpr> {
        if list.named_child_count() as usize > MAX_NODES {
            return vec![PyReceiverExpr::Unknown];
        }
        let mut cursor = list.walk();
        list.named_children(&mut cursor)
            .map(|child| {
                if child.kind() == "list_splat" {
                    child
                        .named_child(0)
                        .and_then(|inner| self.expr(inner))
                        .map(|e| PyReceiverExpr::Item(Box::new(e)))
                        .unwrap_or(PyReceiverExpr::Unknown)
                } else {
                    self.expr(child).unwrap_or(PyReceiverExpr::Unknown)
                }
            })
            .collect()
    }

    fn invalidate(&mut self, node: Node<'_>) {
        let node = if node.kind() == "subscript" {
            let Some(base) = node.child_by_field_name("value") else {
                return;
            };
            // Writing an element mutates a tracked list, but does not
            // rebind an unrelated typed receiver (e.g. a mapping).
            if !matches!(self.lookup(self.text(base)), Some(Value::List(_))) {
                return;
            }
            base
        } else {
            node
        };
        if node.kind() == "identifier" {
            let name = self.text(node).to_string();
            if let Some(value) = self.mutable_lookup(&name) {
                if let Value::List(items) = value {
                    let mut items = items.borrow_mut();
                    items.clear();
                    items.push(PyReceiverExpr::Unknown);
                }
                *value = Value::Unknown;
            }
        }
    }

    // ------------------------------------------------------------------
    // Expression provenance
    // ------------------------------------------------------------------

    fn expr(&self, node: Node<'_>) -> Option<PyReceiverExpr> {
        self.expr_depth(node, 0).map(bounded)
    }

    fn expr_depth(&self, node: Node<'_>, depth: u8) -> Option<PyReceiverExpr> {
        if depth > MAX_DEPTH {
            return None;
        }
        match node.kind() {
            "identifier" | "keyword_identifier" => {
                let name = self.text(node);
                match self.lookup(name) {
                    Some(Value::Expr(e)) => Some(e.clone()),
                    Some(Value::List(_)) => None,
                    Some(Value::Callable(_)) | Some(Value::Unknown) | None => None,
                }
            }
            "attribute" => {
                if self.prefix_is_module(node) {
                    // A dotted module/class path is a name, not the
                    // value a call would return.
                    return None;
                }
                let object = node.child_by_field_name("object")?;
                let attribute = node.child_by_field_name("attribute")?;
                Some(PyReceiverExpr::Field(
                    Box::new(self.expr_depth(object, depth + 1)?),
                    self.text(attribute).to_string(),
                ))
            }
            "call" => {
                let function = node.child_by_field_name("function")?;
                if function.kind() == "attribute" {
                    if self.prefix_is_module(function) {
                        return Some(PyReceiverExpr::Call(
                            self.text(function).to_string(),
                        ));
                    }
                    let object = function.child_by_field_name("object")?;
                    let attribute = function.child_by_field_name("attribute")?;
                    Some(PyReceiverExpr::Method(
                        Box::new(self.expr_depth(object, depth + 1)?),
                        self.text(attribute).to_string(),
                    ))
                } else if matches!(function.kind(), "identifier" | "keyword_identifier") {
                    let name = self.text(function);
                    match self.lookup(name) {
                        None => Some(PyReceiverExpr::Call(name.to_string())),
                        Some(Value::Callable(name)) => {
                            Some(PyReceiverExpr::Call(name.clone()))
                        }
                        // A parameter or local annotated as a class is a
                        // value of that type, not a name with a return
                        // annotation; its call result stays unknown.
                        _ => None,
                    }
                } else {
                    self.expr_depth(function, depth + 1)
                }
            }
            "subscript" => {
                let value = node.child_by_field_name("value")?;
                if value.kind() == "identifier"
                    && let Some(Value::List(items)) = self.lookup(self.text(value))
                {
                    if node
                        .child_by_field_name("subscript")
                        .is_some_and(|s| s.kind() == "slice")
                    {
                        return None;
                    }
                    return element_union(items.borrow().clone()).map(bounded);
                }
                Some(PyReceiverExpr::Item(Box::new(
                    self.expr_depth(value, depth + 1)?,
                )))
            }
            "parenthesized_expression" | "await" | "yield" => {
                self.expr_depth(node.named_child(0)?, depth + 1)
            }
            "conditional_expression" => {
                let mut cursor = node.walk();
                let parts: Vec<Node<'_>> = node.named_children(&mut cursor).collect();
                if parts.len() < 3 {
                    return None;
                }
                union_of(
                    [
                        self.expr_depth(parts[0], depth + 1),
                        self.expr_depth(parts[2], depth + 1),
                    ]
                    .into_iter(),
                )
            }
            "boolean_operator" => {
                let mut cursor = node.walk();
                let parts: Vec<Node<'_>> = node.named_children(&mut cursor).collect();
                union_of(parts.into_iter().map(|p| self.expr_depth(p, depth + 1)))
            }
            "list" | "tuple" | "expression_list" | "set" => None,
            "list_splat" | "dictionary_splat" | "parenthesized_list_splat" => {
                self.expr_depth(node.named_child(0)?, depth + 1)
            }
            "assignment" => {
                // `a = b = f()`: the inner assignment's right is the value.
                self.expr_depth(node.child_by_field_name("right")?, depth + 1)
            }
            _ => None,
        }
    }

    fn prefix_is_module(&self, node: Node<'_>) -> bool {
        let object = node
            .child_by_field_name("object")
            .or_else(|| node.child_by_field_name("function"));
        object.is_some_and(|o| self.module_prefix(o))
            || matches!(node.kind(), "attribute") && {
                let text = self.text(node);
                self.module_aliases.contains_key(text)
            }
    }
}

fn bounded(expr: PyReceiverExpr) -> PyReceiverExpr {
    let mut stack = vec![&expr];
    let mut nodes = 0usize;
    while let Some(e) = stack.pop() {
        nodes += 1;
        if nodes > MAX_NODES {
            return PyReceiverExpr::Unknown;
        }
        match e {
            PyReceiverExpr::Method(inner, _)
            | PyReceiverExpr::Field(inner, _)
            | PyReceiverExpr::Item(inner)
            | PyReceiverExpr::Slot(inner, _) => stack.push(inner),
            PyReceiverExpr::Union(arms) => stack.extend(arms),
            _ => {}
        }
    }
    expr
}

fn element_union(items: Vec<PyReceiverExpr>) -> Option<PyReceiverExpr> {
    match items.len() {
        0 => None,
        1 => items.into_iter().next(),
        _ => Some(PyReceiverExpr::Union(items)),
    }
}

fn union_of(
    items: impl Iterator<Item = Option<PyReceiverExpr>>,
) -> Option<PyReceiverExpr> {
    let mut arms = Vec::new();
    let mut incomplete = false;
    for item in items {
        match item {
            Some(e) => arms.push(e),
            None => incomplete = true,
        }
    }
    if arms.is_empty() {
        return None;
    }
    if incomplete {
        // A mixed union must not narrow to the arm that happened to
        // prove: an unknown sibling keeps the whole expression
        // unprovable for the consumer.
        arms.push(PyReceiverExpr::Unknown);
    }
    if arms.len() == 1 {
        arms.pop().map(bounded)
    } else {
        Some(bounded(PyReceiverExpr::Union(arms)))
    }
}

fn pattern_arity(pattern: Node<'_>) -> usize {
    match pattern.kind() {
        "tuple_pattern" | "list_pattern" | "pattern_list" => {
            let mut cursor = pattern.walk();
            pattern.named_children(&mut cursor).count()
        }
        _ => 1,
    }
}

fn first_parameter_name<'a>(node: Node<'_>, source: &'a [u8]) -> Option<&'a str> {
    let params = node.child_by_field_name("parameters")?;
    let first = params.named_child(0)?;
    let name = match first.kind() {
        "identifier" | "keyword_identifier" => first,
        "typed_parameter" | "typed_default_parameter" | "default_parameter" => {
            first.named_child(0)?
        }
        "list_splat_pattern" | "dictionary_splat_pattern" => first.named_child(0)?,
        _ => return None,
    };
    name.utf8_text(source).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cgg_core::facts::PyReceiverExpr::{
        Annotation, Call, Field, Item, SelfClass, Slot, Union, Unknown,
    };
    use tree_sitter::Parser;

    fn facts(src: &str) -> PythonReceiverFacts {
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_python::LANGUAGE.into())
            .unwrap();
        let tree = parser.parse(src, None).unwrap();
        extract(tree.root_node(), src.as_bytes(), "m")
            .map(|f| *f)
            .unwrap_or_default()
    }

    fn site<'a>(f: &'a PythonReceiverFacts, name: &str) -> &'a PyReceiverExpr {
        &f.sites
            .iter()
            .find(|(_, n, _)| n == name)
            .unwrap_or_else(|| panic!("no {name} site: {:?}", f.sites))
            .2
    }

    fn field<'a>(
        f: &'a PythonReceiverFacts,
        class: &str,
        name: &str,
    ) -> &'a PyReceiverExpr {
        &f.fields
            .iter()
            .find(|(c, n, _)| c == class && n == name)
            .unwrap_or_else(|| panic!("no {class}.{name} field: {:?}", f.fields))
            .2
    }

    fn has_site(f: &PythonReceiverFacts, name: &str) -> bool {
        f.sites.iter().any(|(_, n, _)| n == name)
    }

    #[test]
    fn self_field_from_annotated_parameter_types_a_site() {
        let f = facts(
            "class Context:\n\
             \x20   def __init__(self, command: Command) -> None:\n\
             \x20       self.command = command\n\
             \x20   def to_info_dict(self) -> dict:\n\
             \x20       return self.command.to_info_dict()\n",
        );
        assert_eq!(
            field(&f, "m.Context", "command"),
            &Annotation("Command".into())
        );
        assert_eq!(
            site(&f, "to_info_dict"),
            &Field(Box::new(SelfClass("m.Context".into())), "command".into())
        );
    }

    #[test]
    fn class_annotation_generic_and_comprehension_iterator() {
        let f = facts(
            "class Tuple:\n\
             \x20   types: Sequence[ParamType[Any]]\n\
             \x20   def to_info_dict(self) -> dict:\n\
             \x20       return [ty.to_info_dict() for ty in self.types]\n",
        );
        assert_eq!(
            field(&f, "m.Tuple", "types"),
            &Annotation("Sequence[ParamType[Any]]".into())
        );
        assert_eq!(
            site(&f, "to_info_dict"),
            &Item(Box::new(Field(
                Box::new(SelfClass("m.Tuple".into())),
                "types".into()
            )))
        );
    }

    #[test]
    fn tuple_unpack_from_a_call_return_annotation() {
        let f = facts(
            "def resolve() -> tuple[str, Command, list[str]]:\n\
             \x20   ...\n\
             def run(self, args):\n\
             \x20   name, cmd, rest = resolve()\n\
             \x20   cmd.invoke(rest)\n",
        );
        assert!(
            matches!(site(&f, "invoke"), Slot(inner, 1) if matches!(&**inner, Call(n) if n == "resolve"))
        );
    }

    #[test]
    fn empty_list_append_iterates_the_appended_evidence() {
        let f = facts(
            "class Context:\n\
             \x20   def __init__(self, command: Command):\n\
             \x20       self.command = command\n\
             def run(ctx: Context):\n\
             \x20   contexts = []\n\
             \x20   while pending():\n\
             \x20       contexts.append(ctx)\n\
             \x20   for sub_ctx in contexts:\n\
             \x20       sub_ctx.command.invoke(sub_ctx)\n",
        );
        assert!(
            matches!(site(&f, "invoke"), Field(inner, name) if name == "command"
            && matches!(&**inner, Annotation(t) if t == "Context"))
        );
    }

    #[test]
    fn a_list_local_copied_to_another_name_stays_a_list() {
        let f = facts(
            "def run(ctx: Context):\n\
             \x20   xs = []\n\
             \x20   xs.append(ctx)\n\
             \x20   ys = xs\n\
             \x20   for y in ys:\n\
             \x20       y.invoke()\n",
        );
        assert_eq!(site(&f, "invoke"), &Annotation("Context".into()));
        assert!(!has_site(&f, "append"));
    }

    #[test]
    fn alias_mutation_inside_a_loop_keeps_unknown_elements_unknown() {
        let f = facts(
            "def visit(job: Job, value):\n    xs = [job]\n    ys = xs\n    while pending():\n        xs[0] = value\n    for item in ys:\n        item.render()\n",
        );
        assert!(!has_site(&f, "render"));
    }

    #[test]
    fn unknown_rebinding_drops_the_site() {
        let f = facts(
            "class C:\n\
             \x20   def run(self):\n\
             \x20       x: C = C()\n\
             \x20       x = 1\n\
             \x20       x.m()\n",
        );
        assert!(!has_site(&f, "m"));
    }

    #[test]
    fn stale_capture_after_a_later_rebind_abstains() {
        let f = facts(
            "def outer(x: Job):\n\
             \x20   def inner():\n\
             \x20       x.run()\n\
             \x20   x = make()\n",
        );
        assert!(!has_site(&f, "run"));
    }

    #[test]
    fn a_branch_assignment_abstains() {
        let f = facts(
            "class A:\n\
             \x20   def m(self): pass\n\
             def run(c):\n\
             \x20   x: A = A()\n\
             \x20   if c:\n\
             \x20       x = make()\n\
             \x20   x.m()\n",
        );
        assert!(!has_site(&f, "m"));
    }

    #[test]
    fn a_loop_body_assignment_abstains() {
        let f = facts(
            "class A:\n\
             \x20   def m(self): pass\n\
             def run(c):\n\
             \x20   x: A = A()\n\
             \x20   while c:\n\
             \x20       x = make()\n\
             \x20   x.m()\n",
        );
        assert!(!has_site(&f, "m"));
    }

    #[test]
    fn a_mixed_conditional_expression_keeps_the_unknown_arm() {
        let f = facts(
            "class A:\n\
             \x20   def m(self): pass\n\
             def run(c):\n\
             \x20   x = A() if c else 1\n\
             \x20   x.m()\n",
        );
        assert!(matches!(
            site(&f, "m"),
            Union(arms) if arms.iter().any(|a| matches!(a, Unknown))
        ));
    }

    #[test]
    fn a_bare_function_value_is_not_its_return_value() {
        let f = facts(
            "class A:\n\
             \x20   def m(self): pass\n\
             def make() -> A: ...\n\
             def run():\n\
             \x20   x = make\n\
             \x20   x.m()\n",
        );
        assert!(!has_site(&f, "m"));
    }

    #[test]
    fn a_called_function_is_its_return_value() {
        let f = facts(
            "class A:\n\
             \x20   def m(self): pass\n\
             def make() -> A: ...\n\
             def run():\n\
             \x20   x = make()\n\
             \x20   x.m()\n",
        );
        assert_eq!(site(&f, "m"), &Call("make".into()));
    }

    #[test]
    fn a_lexical_def_is_not_resolved_through_the_module_of_the_same_name() {
        let f = facts(
            "class A:\n\
             \x20   def m(self): pass\n\
             def helper() -> A: ...\n\
             def run():\n\
             \x20   def helper(): ...\n\
             \x20   x = helper()\n\
             \x20   x.m()\n",
        );
        assert!(!has_site(&f, "m"));
    }

    #[test]
    fn declared_annotation_wins_over_a_later_assignment() {
        let f = facts(
            "class P:\n\
             \x20   type: ParamType\n\
             \x20   def __init__(self):\n\
             \x20       self.type = convert_type()\n",
        );
        assert_eq!(field(&f, "m.P", "type"), &Annotation("ParamType".into()));
    }

    #[test]
    fn an_untyped_field_write_is_present_but_unknown() {
        let f = facts(
            "class C:\n\
             \x20   def __init__(self, x):\n\
             \x20       self.v = x\n",
        );
        assert_eq!(field(&f, "m.C", "v"), &Unknown);
    }

    #[test]
    fn conflicting_declared_annotations_are_unknown() {
        let f = facts(
            "class C:\n\
             \x20   a: A\n\
             \x20   a: B\n",
        );
        assert_eq!(field(&f, "m.C", "a"), &Unknown);
    }

    #[test]
    fn a_missing_return_still_gets_an_entry() {
        let f = facts("def run(self):\n\x20   pass\n");
        assert!(
            f.returns
                .iter()
                .any(|(qn, r)| qn == "m.run" && r.is_empty())
        );
    }

    #[test]
    fn a_duplicate_without_annotation_blocks_the_typed_copy() {
        let f = facts(
            "def run() -> Command: ...\n\
             def run(): ...\n",
        );
        assert!(
            f.returns
                .iter()
                .any(|(qn, r)| qn == "m.run" && r.is_empty())
        );
    }

    #[test]
    fn everything_annotated_keeps_all_overloads() {
        let f = facts(
            "@overload\n\
             def command(name: str) -> Command:\n\
             \x20   ...\n\
             @overload\n\
             def command(name: str, help: str) -> Command:\n\
             \x20   ...\n",
        );
        assert_eq!(
            f.returns
                .iter()
                .filter(|(qn, r)| qn == "m.command" && r == "Command")
                .count(),
            2
        );
    }

    #[test]
    fn a_deep_attribute_chain_is_cut_by_the_depth_cap() {
        let mut src = String::from("def run(a):\n    x = a");
        for _ in 0..20 {
            src.push_str(".b");
        }
        src.push_str("\n    x.m()\n");
        let f = facts(&src);
        assert!(!has_site(&f, "m"));
    }

    #[test]
    fn a_long_list_fan_is_cut_by_the_node_budget() {
        let mut src = String::from("def run():\n    x = [a");
        for _ in 0..40 {
            src.push_str(", a");
        }
        src.push_str("]\n    for y in x:\n        y.m()\n");
        let f = facts(&src);
        assert!(!has_site(&f, "m"));
    }

    #[test]
    fn imported_call_result_is_a_local_proof() {
        let f = facts(
            "from .globals import get_current_context\n\
             class Context:\n\
             \x20   def invoke(self, f):\n\
             \x20       ctx = get_current_context()\n\
             \x20       ctx.invoke(f)\n",
        );
        assert!(matches!(site(&f, "invoke"), Call(n) if n == "get_current_context"));
    }

    #[test]
    fn a_shadowed_imported_call_is_not_a_call_proof() {
        let f = facts(
            "from .globals import get_current_context\n\
             def run(get_current_context: object):\n\
             \x20   ctx = get_current_context()\n\
             \x20   ctx.invoke()\n",
        );
        assert!(!has_site(&f, "invoke"));
    }

    #[test]
    fn a_module_receiver_alone_is_not_a_proof() {
        let f = facts(
            "import click.types as types\n\
             def run():\n\
             \x20   types.convert_type()\n",
        );
        assert!(!has_site(&f, "convert_type"));
    }
}
