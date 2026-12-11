//! Configuration-guard evaluation for the opt-in C passes.
//!
//! A `--c-profile` unit names the macros a translation unit really sees
//! (`defined` with its integer value, or explicitly `undefined`). Both the
//! field-dispatch facts ([`super::c_indirect`]) and the macro definitions
//! that feed them ([`super::c_macro`]) need the same question answered:
//! *is the source here compiled at all?* This module answers it over the
//! enclosing `#if` arms.
//!
//! The answer is deliberately three-valued. An arm is `No` only when the
//! profile proves it: the macro is explicitly undefined for `#ifdef`, an
//! integer zero for `#if`, or an earlier arm is proved active. It is
//! `Yes` only when the profile proves the whole chain selects it. Every
//! other case — a macro the profile does not list, one the file itself
//! defines or `#undef`s, an expression beyond this evaluator — is
//! `Unknown`, and callers keep the fact. A wrongly dropped edge is worse
//! than a spare one, so unknown never reads as false.
//!
//! The profile is a statement about the effective configuration, not a
//! preprocessor: an unevaluable expression stays unknown rather than
//! being guessed from a partial expansion.

use std::collections::{BTreeMap, HashSet};

use tree_sitter::Node;

use super::c_macro::{include_guard, linkage_wrapper};

/// What the guards enclosing a byte prove about its configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Active {
    /// Every enclosing branch is provably compiled.
    Yes,
    /// Some enclosing branch is provably not compiled.
    No,
    /// At least one branch cannot be decided from the profile.
    Unknown,
}

impl Active {
    /// `false` only when the configuration is proved against the site.
    pub(crate) fn definitely_inactive(self) -> bool {
        self == Active::No
    }
}

/// A macro's `defined` state, or the lack of a proof.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Defines {
    Yes,
    No,
    Unknown,
}

/// One file's guard evaluator. Construct only when a profile applies.
pub(crate) struct Guards<'a> {
    src: &'a [u8],
    profile: &'a BTreeMap<String, Option<i64>>,
    /// Names the file itself defines or undefines. Their effective value
    /// depends on the directives, their order and their own guards, so a
    /// profile value is not applied to them.
    redefined: HashSet<String>,
}

impl<'a> Guards<'a> {
    /// Build an evaluator, collecting the names the file redefines once.
    pub(crate) fn new(
        root: Node,
        src: &'a [u8],
        profile: &'a BTreeMap<String, Option<i64>>,
    ) -> Self {
        let mut redefined = HashSet::new();
        let mut root = root;
        while let Some(parent) = root.parent() {
            root = parent;
        }
        collect_redefinitions(root, src, &mut redefined);
        Self {
            src,
            profile,
            redefined,
        }
    }

    /// The configuration state of `node`: the conjunction of every
    /// enclosing arm. Also usable on a conditional definition's own node
    /// to decide whether the alias exists ([`Active::definitely_inactive`]).
    pub(crate) fn active_at(&self, node: Node) -> Active {
        let mut state = Active::Yes;
        let mut parent = node.parent();
        while let Some(n) = parent {
            if is_arm(n) {
                // The chain is evaluated once, at the arm that holds the
                // site; its earlier arms are part of that evaluation.
                let head = chain_head(n);
                match self.arm(n) {
                    Active::No => return Active::No,
                    Active::Unknown => state = Active::Unknown,
                    Active::Yes => {}
                }
                parent = head.parent();
                continue;
            }
            if n.kind() == "translation_unit" {
                break;
            }
            parent = n.parent();
        }
        state
    }

    /// The configuration between `node` and `ancestor` (exclusive): the
    /// arms that hold the node without the definition's own outer arms.
    /// Used for a return inside an accessor body against the definition.
    pub(crate) fn active_between(&self, node: Node, ancestor: Node) -> Active {
        let mut state = Active::Yes;
        let mut parent = node.parent();
        while let Some(n) = parent {
            if n == ancestor {
                break;
            }
            if is_arm(n) {
                let head = chain_head(n);
                match self.arm(n) {
                    Active::No => return Active::No,
                    Active::Unknown => state = Active::Unknown,
                    Active::Yes => {}
                }
                parent = head.parent();
                continue;
            }
            parent = n.parent();
        }
        state
    }

    /// The arm's own selection state, considering every earlier arm.
    fn arm(&self, arm: Node) -> Active {
        let head = chain_head(arm);
        let mut unknown_before = false;
        let mut candidate = head;
        loop {
            let own = self.condition(candidate);
            if candidate == arm {
                return match own {
                    Active::No => Active::No,
                    Active::Yes if !unknown_before => Active::Yes,
                    Active::Yes | Active::Unknown => Active::Unknown,
                };
            }
            match own {
                // An earlier arm always wins; nothing later can compile.
                Active::Yes => return Active::No,
                Active::No => {}
                Active::Unknown => unknown_before = true,
            }
            let Some(next) = candidate.child_by_field_name("alternative") else {
                return Active::Unknown;
            };
            candidate = next;
        }
    }

    /// Whether one arm's condition selects it, ignoring earlier arms.
    fn condition(&self, arm: Node) -> Active {
        if include_guard(arm, self.src) || linkage_wrapper(arm, self.src) {
            return Active::Yes;
        }
        match arm.kind() {
            "preproc_ifdef" | "preproc_elifdef" => {
                let Some(name) = arm.child_by_field_name("name") else {
                    return Active::Unknown;
                };
                let state = tri(self.defines(text(self.src, name)));
                let negated = arm
                    .child(0)
                    .is_some_and(|c| matches!(c.kind(), "#ifndef" | "#elifndef"));
                if negated { invert(state) } else { state }
            }
            "preproc_if" | "preproc_elif" => {
                let Some(cond) = arm.child_by_field_name("condition") else {
                    return Active::Unknown;
                };
                match self.expr(cond) {
                    Some(0) => Active::No,
                    Some(_) => Active::Yes,
                    None => Active::Unknown,
                }
            }
            // Reaching an `#else` means no earlier arm was selected; its
            // own contribution is unconditional.
            "preproc_else" => Active::Yes,
            _ => Active::Yes,
        }
    }

    fn defines(&self, name: &str) -> Defines {
        if self.redefined.contains(name) {
            return Defines::Unknown;
        }
        match self.profile.get(name) {
            Some(Some(_)) => Defines::Yes,
            Some(None) => Defines::No,
            None => Defines::Unknown,
        }
    }

    /// `defined(NAME)`: 1 or 0 only when the profile has an answer.
    fn defined_value(&self, node: Node) -> Option<i64> {
        match self.defines(text(self.src, node)) {
            Defines::Yes => Some(1),
            Defines::No => Some(0),
            Defines::Unknown => None,
        }
    }

    /// A constant integer expression, or `None` when it is not one here.
    ///
    /// Deliberately narrow: a literal, a plain identifier, `defined`, `!`,
    /// `&&`/`||`, a comparison, or grouping. The profile stores plain
    /// integers with no width or signedness, so arithmetic, bitwise
    /// operators, casts and character constants abstain instead of
    /// guessing at C's promotions (`-1 < 1U` is false in C).
    fn expr(&self, node: Node) -> Option<i64> {
        match node.kind() {
            "number_literal" => integer(text(self.src, node)),
            "identifier" => match self.defines(text(self.src, node)) {
                // An explicitly undefined macro is the integer zero.
                Defines::No => Some(0),
                Defines::Yes => self.profile.get(text(self.src, node)).and_then(|v| *v),
                Defines::Unknown => None,
            },
            "preproc_defined" => self.defined_value(node.named_child(0)?),
            "parenthesized_expression" => self.expr(node.named_child(0)?),
            // `defined(X)` reaches the grammar as a call in some releases.
            "call_expression" => {
                let func = node.child_by_field_name("function")?;
                if text(self.src, func) != "defined" {
                    return None;
                }
                let args = node.child_by_field_name("arguments")?;
                self.defined_value(args.named_child(0)?)
            }
            "unary_expression" => {
                if text(self.src, node.child_by_field_name("operator")?) != "!" {
                    return None;
                }
                match self.expr(node.child_by_field_name("argument")?)? {
                    0 => Some(1),
                    _ => Some(0),
                }
            }
            "binary_expression" => self.binary(node),
            _ => None,
        }
    }

    fn binary(&self, node: Node) -> Option<i64> {
        let op = text(self.src, node.child_by_field_name("operator")?);
        let left = node.child_by_field_name("left")?;
        let right = node.child_by_field_name("right")?;
        let l = self.expr(left);
        // Short-circuit when one operand decides the result alone.
        match op {
            "&&" => {
                return match l {
                    Some(0) => Some(0),
                    Some(_) => self.expr(right).map(|r| i64::from(r != 0)),
                    None => (self.expr(right) == Some(0)).then_some(0),
                };
            }
            "||" => {
                return match l {
                    Some(0) => self.expr(right).map(|r| i64::from(r != 0)),
                    Some(_) => Some(1),
                    // Unproved on the left: only a proved-nonzero right
                    // alone makes the disjunction true.
                    None => match self.expr(right) {
                        Some(0) | None => None,
                        Some(_) => Some(1),
                    },
                };
            }
            _ => {}
        }
        let l = l?;
        let r = self.expr(right)?;
        Some(match op {
            "==" => i64::from(l == r),
            "!=" => i64::from(l != r),
            "<" => i64::from(l < r),
            "<=" => i64::from(l <= r),
            ">" => i64::from(l > r),
            ">=" => i64::from(l >= r),
            _ => return None,
        })
    }
}

fn is_arm(node: Node) -> bool {
    matches!(
        node.kind(),
        "preproc_if"
            | "preproc_ifdef"
            | "preproc_elif"
            | "preproc_elifdef"
            | "preproc_else"
    )
}

/// The first arm of the chain `arm` belongs to.
fn chain_head(mut node: Node) -> Node {
    while let Some(parent) = node.parent()
        && is_arm(parent)
        && parent.child_by_field_name("alternative") == Some(node)
    {
        node = parent;
    }
    node
}

fn collect_redefinitions(node: Node, src: &[u8], out: &mut HashSet<String>) {
    if matches!(node.kind(), "preproc_def" | "preproc_function_def")
        && let Some(name) = node.child_by_field_name("name")
    {
        out.insert(text(src, name).to_string());
        return;
    }
    // `#undef` shares the `preproc_call` shape with `#pragma` and friends.
    if node.kind() == "preproc_call"
        && node
            .child_by_field_name("directive")
            .is_some_and(|d| text(src, d).trim() == "#undef")
    {
        let rest = node
            .child_by_field_name("argument")
            .map(|a| text(src, a))
            .or_else(|| node.child(1).map(|a| text(src, a)))
            .unwrap_or("");
        if let Some(name) = rest.split_whitespace().next() {
            out.insert(name.to_string());
        }
        return;
    }
    let mut c = node.walk();
    if c.goto_first_child() {
        loop {
            collect_redefinitions(c.node(), src, out);
            if !c.goto_next_sibling() {
                break;
            }
        }
    }
}

fn text<'s>(src: &'s [u8], node: Node) -> &'s str {
    node.utf8_text(src).unwrap_or("")
}

fn tri(d: Defines) -> Active {
    match d {
        Defines::Yes => Active::Yes,
        Defines::No => Active::No,
        Defines::Unknown => Active::Unknown,
    }
}

fn invert(a: Active) -> Active {
    match a {
        Active::Yes => Active::No,
        Active::No => Active::Yes,
        Active::Unknown => Active::Unknown,
    }
}

/// A signed integer literal, base prefix and `L`/`LL` suffix included.
/// An unsigned literal abstains: the profile carries no signedness.
fn integer(text: &str) -> Option<i64> {
    if text.bytes().any(|b| b == b'u' || b == b'U') {
        return None;
    }
    let t = text.trim_end_matches(['l', 'L']);
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        i64::from_str_radix(hex, 16).ok()
    } else if t.len() > 1 && t.starts_with('0') {
        i64::from_str_radix(&t[1..], 8).ok()
    } else {
        t.parse().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tree_sitter::Parser;

    /// The configuration state of the `site;` statement in `source`.
    fn active(profile: &[(&str, Option<i64>)], source: &str) -> Active {
        let at = source.find("site;").expect("source marks a site");
        let mut p = Parser::new();
        p.set_language(&tree_sitter_c::LANGUAGE.into()).unwrap();
        let tree = p.parse(source, None).unwrap();
        let node = tree
            .root_node()
            .descendant_for_byte_range(at, at + 1)
            .unwrap();

        let profile: BTreeMap<String, Option<i64>> = profile
            .iter()
            .map(|(k, v)| ((*k).to_string(), *v))
            .collect();
        Guards::new(tree.root_node(), source.as_bytes(), &profile).active_at(node)
    }

    #[test]
    fn ifdef_is_three_valued() {
        assert_eq!(
            active(&[("X", Some(1))], "#ifdef X\nsite;\n#endif"),
            Active::Yes
        );
        assert_eq!(
            active(&[("X", None)], "#ifdef X\nsite;\n#endif"),
            Active::No
        );
        assert_eq!(active(&[], "#ifdef X\nsite;\n#endif"), Active::Unknown);
    }

    #[test]
    fn ifndef_is_the_opposite() {
        assert_eq!(
            active(&[("X", Some(1))], "#ifndef X\nsite;\n#endif"),
            Active::No
        );
        assert_eq!(
            active(&[("X", None)], "#ifndef X\nsite;\n#endif"),
            Active::Yes
        );
        assert_eq!(active(&[], "#ifndef X\nsite;\n#endif"), Active::Unknown);
    }

    #[test]
    fn a_guarded_macro_is_not_applied_to_a_file_that_redefines_it() {
        assert_eq!(
            active(&[("X", Some(1))], "#undef X\n#ifdef X\nsite;\n#endif"),
            Active::Unknown
        );
    }

    #[test]
    fn else_runs_only_when_the_arm_above_cannot() {
        assert_eq!(
            active(&[("X", Some(0))], "#if X\nsite;\n#else\nb;\n#endif"),
            Active::No
        );
        assert_eq!(
            active(&[("X", Some(0))], "#if X\na;\n#else\nsite;\n#endif"),
            Active::Yes
        );
        assert_eq!(
            active(&[("X", Some(1))], "#if X\na;\n#else\nsite;\n#endif"),
            Active::No
        );
        assert_eq!(
            active(&[], "#if X\na;\n#else\nsite;\n#endif"),
            Active::Unknown
        );
    }

    #[test]
    fn an_unknown_earlier_arm_keeps_the_first_arm_selected() {
        // `#elif` after an undecidable `#if` is not provably first.
        assert_eq!(
            active(&[("Y", Some(1))], "#if X\na;\n#elif Y\nsite;\n#endif"),
            Active::Unknown
        );
        // All earlier arms provably false, own condition true.
        assert_eq!(
            active(
                &[("X", Some(0)), ("Y", Some(1))],
                "#if X\na;\n#elif Y\nsite;\n#endif"
            ),
            Active::Yes
        );
    }

    #[test]
    fn nested_arms_conjoin() {
        assert_eq!(
            active(
                &[("X", Some(1)), ("Y", None)],
                "#ifdef X\n#ifdef Y\nsite;\n#endif\n#endif"
            ),
            Active::No
        );
        assert_eq!(
            active(
                &[("X", Some(1)), ("Y", None)],
                "#ifdef X\n#ifdef Y\nsite;\n#endif\n#endif"
            ),
            Active::No
        );
        assert_eq!(
            active(
                &[("X", Some(1)), ("Y", Some(1))],
                "#ifdef X\n#ifdef Y\nsite;\n#endif\n#endif"
            ),
            Active::Yes
        );
        assert_eq!(
            active(
                &[("X", None), ("Y", Some(1))],
                "#ifdef X\n#ifdef Y\nsite;\n#endif\n#endif"
            ),
            Active::No
        );
    }

    #[test]
    fn defined_expression_and_zero_value() {
        assert_eq!(
            active(&[("X", None)], "#if defined(X)\nsite;\n#endif"),
            Active::No
        );
        assert_eq!(
            active(&[("X", None)], "#if !defined(X)\nsite;\n#endif"),
            Active::Yes
        );
        assert_eq!(
            active(&[("X", Some(0))], "#if !defined(X)\nsite;\n#endif"),
            Active::No
        );
        assert_eq!(
            active(&[("X", Some(0))], "#if X\nsite;\n#endif"),
            Active::No
        );
        assert_eq!(active(&[("X", None)], "#if X\nsite;\n#endif"), Active::No);
        assert_eq!(active(&[("X", None)], "#if !X\nsite;\n#endif"), Active::Yes);
        assert_eq!(
            active(&[("X", Some(7))], "#if X > 2\nsite;\n#endif"),
            Active::Yes
        );
        assert_eq!(active(&[], "#if 1\nsite;\n#endif"), Active::Yes);
        assert_eq!(active(&[], "#if 0\nsite;\n#endif"), Active::No);
    }

    #[test]
    fn defined_of_a_missing_macro_is_unknown() {
        assert_eq!(
            active(&[], "#if defined(X)\nsite;\n#endif"),
            Active::Unknown
        );
        assert_eq!(
            active(&[], "#if !defined(X)\nsite;\n#endif"),
            Active::Unknown
        );
    }

    #[test]
    fn an_unknown_disjunct_needs_a_proved_truth() {
        assert_eq!(
            active(&[("X", Some(0))], "#if X || Y\nsite;\n#endif"),
            Active::Unknown
        );
        assert_eq!(
            active(&[("X", Some(1))], "#if X || Y\nsite;\n#endif"),
            Active::Yes
        );
        assert_eq!(
            active(&[("Y", Some(1))], "#if X || Y\nsite;\n#endif"),
            Active::Yes
        );
    }

    #[test]
    fn an_unsigned_literal_abstains() {
        assert_eq!(
            active(&[("X", Some(0))], "#if X < 1U\nsite;\n#endif"),
            Active::Unknown
        );
    }

    #[test]
    fn elifndef_negates() {
        let head = "#if 0\na;\n#elifndef X\nsite;\n#endif";
        assert_eq!(active(&[("X", None)], head), Active::Yes);
        assert_eq!(active(&[("X", Some(1))], head), Active::No);
        assert_eq!(active(&[], head), Active::Unknown);
    }

    #[test]
    fn an_include_guard_does_not_decide_an_inner_arm() {
        assert_eq!(
            active(
                &[],
                "#ifndef H\n#define H\n#if X\na;\n#else\nsite;\n#endif\n#endif"
            ),
            Active::Unknown
        );
    }

    #[test]
    fn active_between_stops_at_the_definition() {
        let between = |profile: &[(&str, Option<i64>)]| {
            let source = "#ifdef B\nvoid g(void) {\n#ifdef A\nreturn;\n#endif\n}\n#endif";
            let at = source.find("return").unwrap();
            let mut p = Parser::new();
            p.set_language(&tree_sitter_c::LANGUAGE.into()).unwrap();
            let tree = p.parse(source, None).unwrap();
            let node = tree
                .root_node()
                .descendant_for_byte_range(at, at + 1)
                .unwrap();
            let mut def = node;
            while def.kind() != "function_definition" {
                def = def.parent().unwrap();
            }
            let profile: BTreeMap<String, Option<i64>> = profile
                .iter()
                .map(|(k, v)| ((*k).to_string(), *v))
                .collect();
            Guards::new(tree.root_node(), source.as_bytes(), &profile)
                .active_between(node, def)
        };
        // The undecided outer `#ifdef B` is excluded.
        assert_eq!(between(&[("A", Some(1))]), Active::Yes);
        assert_eq!(between(&[("A", None)]), Active::No);
        assert_eq!(between(&[]), Active::Unknown);
    }

    #[test]
    fn an_unknown_operand_is_not_false() {
        assert_eq!(
            active(&[("X", Some(1))], "#if X && Y\nsite;\n#endif"),
            Active::Unknown
        );
        // A known false still decides the conjunction.
        assert_eq!(
            active(&[("X", Some(0))], "#if X && Y\nsite;\n#endif"),
            Active::No
        );
    }
}
