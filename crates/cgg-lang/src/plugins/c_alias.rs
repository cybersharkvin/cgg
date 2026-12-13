//! Same-file object-like aliases. Only the last provably active definition
//! before the call can rename it. Header and linkage proofs follow extraction.
use super::c_profile::{Active, Guards};
use super::template_instances::is_ident;
use std::collections::HashMap;
use tree_sitter::Node;

#[derive(Default)]
pub(super) struct Aliases {
    last: HashMap<String, (u32, Replacement)>,
}
enum Replacement {
    Identifier(String),
    Function,
    Blocked,
}

impl Aliases {
    pub(super) fn record(&mut self, node: Node, src: &[u8], guards: &Guards<'_>) {
        let text = |n: Node| n.utf8_text(src).unwrap_or("").trim();
        let (name, replacement) = match node.kind() {
            "preproc_call"
                if node.child_by_field_name("directive").map(text) == Some("#undef") =>
            {
                let Some(name) = node
                    .child_by_field_name("argument")
                    .map(text)
                    .and_then(|s| s.split_whitespace().next())
                else {
                    return;
                };
                (name, Replacement::Blocked)
            }
            "preproc_def" | "preproc_function_def" => {
                let Some(name) = node.child_by_field_name("name").map(text) else {
                    return;
                };
                let replacement = if node.kind() == "preproc_function_def" {
                    Replacement::Function
                } else if let Some(id) = node
                    .child_by_field_name("value")
                    .map(text)
                    .filter(|s| is_ident(s))
                {
                    Replacement::Identifier(id.into())
                } else {
                    Replacement::Blocked
                };
                (name, replacement)
            }
            _ => return,
        };
        let replacement = match guards.active_at(node) {
            Active::No => return,
            Active::Unknown => Replacement::Blocked,
            Active::Yes => replacement,
        };
        self.last
            .insert(name.into(), (node.start_byte() as u32, replacement));
    }

    pub(super) fn resolve(&self, name: &str) -> Option<(String, Vec<(String, u32)>)> {
        let mut cur = name;
        let mut chain = Vec::new();
        for _ in 0..8 {
            match self.last.get(cur) {
                Some((byte, Replacement::Identifier(next))) => {
                    chain.push((cur.to_owned(), *byte));
                    cur = next;
                }
                Some((_, Replacement::Blocked)) => return None,
                _ => return (!chain.is_empty()).then(|| (cur.to_owned(), chain)),
            }
        }
        None
    }
}
