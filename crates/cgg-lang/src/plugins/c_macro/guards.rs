//! When a conditional macro definition is known to take effect.
//!
//! Two shapes bind the name once their group ends, provided no earlier
//! definition of it overrides them: a self-default `#ifndef NAME` (the
//! definition is skipped exactly when a prior override exists) and an
//! alternative chain whose every arm defines the same name and ends in
//! `#else` (some arm always runs). A definition in an earlier arm of such
//! a chain is still optional — only its target may be borrowed when the
//! final fallback is visible — so it gets no offset.
//!
//! An enclosing conditional must be one of those shapes too, or the
//! group's end guarantees nothing: `#if CONFIG` above the group makes it
//! optional again. Conventional whole-file include guards are transparent.

use tree_sitter::Node;

use super::body_calls::{include_guard, linkage_wrapper};

/// The byte offset at which `node` (a `preproc_function_def` of `name`)
/// is known to bind, or `None` when its group does not guarantee one.
pub(super) fn guard_end(node: Node, src: &[u8], name: &str) -> Option<u32> {
    let arm = node.parent()?;
    let mut chain = chain_head(arm);
    // The definition itself: only the self-default consequent or the final
    // `#else` of an exhaustive chain is the guaranteed fallback.
    let guaranteed = is_self_default(chain, src, name) && arm == chain
        || arm.kind() == "preproc_else" && exhaustive(chain, src, name);
    if !guaranteed {
        return None;
    }
    // The group's guarantee holds only if every enclosing conditional
    // keeps it.
    let mut ready = chain.end_byte() as u32;
    loop {
        let mut parent = chain.parent()?;
        while matches!(parent.kind(), "declaration_list" | "linkage_specification") {
            parent = parent.parent()?;
        }
        if parent.kind() == "translation_unit" {
            return Some(ready);
        }
        if !is_arm(parent) {
            return None;
        }
        let outer = chain_head(parent);
        if include_guard(outer, src) {
            return Some(ready);
        }
        if linkage_wrapper(outer, src) {
            chain = outer;
            continue;
        }
        let keeps = if is_self_default(outer, src, name) {
            // The consequent runs whenever no override exists; an
            // alternative needs the consequent to define the name itself.
            parent == outer || defines_direct(outer, src, name)
        } else {
            exhaustive(outer, src, name)
        };
        if !keeps {
            return None;
        }
        chain = outer;
        ready = chain.end_byte() as u32;
    }
}

fn is_arm(n: Node) -> bool {
    matches!(
        n.kind(),
        "preproc_if"
            | "preproc_ifdef"
            | "preproc_elif"
            | "preproc_elifdef"
            | "preproc_else"
    )
}

/// The head of the chain an arm belongs to.
fn chain_head(mut n: Node) -> Node {
    while let Some(p) = n.parent()
        && is_arm(p)
        && p.child_by_field_name("alternative") == Some(n)
    {
        n = p;
    }
    n
}

fn is_self_default(n: Node, src: &[u8], name: &str) -> bool {
    n.kind() == "preproc_ifdef"
        && n.child(0).is_some_and(|d| d.kind() == "#ifndef")
        && n.child_by_field_name("name")
            .is_some_and(|d| &src[d.byte_range()] == name.as_bytes())
}

/// Whether the arm directly holds a function-like definition of `name`.
fn defines_direct(arm: Node, src: &[u8], name: &str) -> bool {
    let mut c = arm.walk();
    arm.named_children(&mut c).any(|d| {
        d.kind() == "preproc_function_def"
            && d.child_by_field_name("name")
                .is_some_and(|n| &src[n.byte_range()] == name.as_bytes())
    })
}

/// A chain with a final `#else` where every arm directly defines `name`.
fn exhaustive(chain: Node, src: &[u8], name: &str) -> bool {
    let mut arm = chain;
    loop {
        if !defines_direct(arm, src, name) {
            return false;
        }
        match arm.child_by_field_name("alternative") {
            Some(next) => arm = next,
            None => return arm.kind() == "preproc_else",
        }
    }
}
