//! Expansion of file-scope brace initializers for the opt-in table pass.
//!
//! Extraction keeps the item tree a table initializer wrote, macro
//! invocations unexpanded. A table may be filled through a macro such as
//! `#define SLOTS {a, b}`; splice those values at the initializer's use site.
//!
//! Only the shapes a slot can be read from survive: a bare designator, a
//! brace list, a `.field`/`[index]` designator, or a macro. Anything else
//! becomes [`CInitItem::Other`]. Expansion is bounded. A call whose
//! replacement cannot be determined does not name a callback target.

use cgg_core::facts::FileFacts;
use cgg_core::indirect_c::{CInitIndex, CInitItem};

use super::body_calls::Index;
use super::{MAX_EXPANSION_BYTES, substitute};
use tree_sitter::{Node, Parser};

/// Nested macro replacement depth.
const MAX_DEPTH: u8 = 16;
/// Items one expanded declaration may hold.
const MAX_ITEMS: usize = 16 * 1024;

/// Expand every initializer of every C file.
pub(super) fn expand(
    files: &mut [&mut FileFacts],
    index: &Index<'_>,
    parser: &mut Parser,
) {
    for (file, f) in files.iter_mut().enumerate() {
        if f.language != "c" {
            continue;
        }
        let Some(cf) = f.c_indirect.as_deref_mut() else {
            continue;
        };
        for decl in &mut cf.initializers {
            let mut exp = Expander {
                index,
                file,
                parser,
                depth: 0,
                steps: 0,
                items: 0,
            };
            decl.items = exp.items(std::mem::take(&mut decl.items), None);
        }
    }
}

struct Expander<'a, 'b, 'p> {
    index: &'a Index<'b>,
    file: usize,
    parser: &'p mut Parser,
    depth: u8,
    steps: u32,
    items: usize,
}

impl Expander<'_, '_, '_> {
    fn items(&mut self, items: Vec<CInitItem>, at: Option<u32>) -> Vec<CInitItem> {
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            if self.items >= MAX_ITEMS {
                out.push(CInitItem::Other);
                continue;
            }
            let mut expanded = self.item(item, at);
            self.items += expanded.len();
            out.append(&mut expanded);
        }
        out
    }

    /// One item to the zero or more items it expands to.
    fn item(&mut self, item: CInitItem, at: Option<u32>) -> Vec<CInitItem> {
        match item {
            CInitItem::Name { name, byte } => {
                let resolve = at.unwrap_or(byte);
                let r = self.index.object(self.file, resolve, &name);
                match r {
                    Some(value) => match self.replacement(value, resolve) {
                        Some(items) => items,
                        None => vec![CInitItem::Name { name, byte }],
                    },
                    None => vec![CInitItem::Name { name, byte }],
                }
            }
            CInitItem::Macro { name, args, byte } => {
                let resolve = at.unwrap_or(byte);
                match self.call(&name, &args, resolve) {
                    Some(items) => items,
                    // An unresolved call may still return a function; it
                    // is not the address of a function of that name.
                    None => vec![CInitItem::Other],
                }
            }
            CInitItem::List(inner) => vec![CInitItem::List(self.items(inner, at))],
            CInitItem::Field { name, byte, value } => {
                let mut expanded = self.item(*value, at);
                let value = match expanded.len() {
                    1 => expanded.pop().unwrap(),
                    _ => CInitItem::List(expanded),
                };
                vec![CInitItem::Field {
                    name,
                    byte,
                    value: Box::new(value),
                }]
            }
            CInitItem::Index { index, byte, value } => {
                let index = match index {
                    CInitIndex::Macro(name) => match self
                        .index
                        .object(self.file, at.unwrap_or(byte), &name)
                        .and_then(cgg_core::indirect_c::slot_index)
                    {
                        Some(n) => CInitIndex::Literal(n),
                        None => CInitIndex::Macro(name),
                    },
                    literal => literal,
                };
                let mut expanded = self.item(*value, at);
                let value = match expanded.len() {
                    1 => expanded.pop().unwrap(),
                    _ => CInitItem::List(expanded),
                };
                vec![CInitItem::Index {
                    index,
                    byte,
                    value: Box::new(value),
                }]
            }
            other => vec![other],
        }
    }

    fn call(&mut self, name: &str, args: &str, byte: u32) -> Option<Vec<CInitItem>> {
        self.step()?;
        let args = args
            .trim()
            .strip_prefix('(')
            .and_then(|a| a.strip_suffix(')'))
            .unwrap_or(args);
        let d = self.index.fn_definition(self.file, byte, name);
        let Some((file, i)) = d else {
            return self.object_on_call(name, byte);
        };
        self.depth += 1;
        let result = (self.depth <= MAX_DEPTH)
            .then(|| self.index.macros[file][i].clone())
            .and_then(|m| substitute(&m, args))
            .and_then(|text| self.replacement(&text, byte));
        self.depth -= 1;
        result
    }

    /// A macro call written where the name in effect is only an object
    /// macro (a pasted table fragment invoked with no arguments is rare
    /// but legal through parentheses, `(SLOTS)`).
    fn object_on_call(&mut self, name: &str, byte: u32) -> Option<Vec<CInitItem>> {
        let value = self.index.object(self.file, byte, name)?;
        self.replacement(value, byte)
    }

    fn replacement(&mut self, text: &str, at: u32) -> Option<Vec<CInitItem>> {
        self.step()?;
        let text = text.trim();
        if text.is_empty() || text.len() > MAX_EXPANSION_BYTES {
            return None;
        }
        let src = format!("void _cgg(void) {{ int _v[] = {{ {text} }}; }}");
        let tree = self.parser.parse(&src, None)?;
        let list = first_initializer(tree.root_node())?;
        let out = self.extract(list, src.as_bytes());
        // The replacement's own items can hold further macros at any
        // depth, including below a brace list.
        self.depth += 1;
        let result = if self.depth <= MAX_DEPTH {
            Some(self.items(out, Some(at)))
        } else {
            Some(out)
        };
        self.depth -= 1;
        result
    }

    fn step(&mut self) -> Option<()> {
        self.steps += 1;
        (self.steps <= 4096).then_some(())
    }

    fn extract(&mut self, list: Node, src: &[u8]) -> Vec<CInitItem> {
        children(list, src)
    }
}

/// Named children of a list, an `ERROR` node's own children spliced in
/// place: `PREFIX(a) NEXT` parses as a call plus an ERROR-wrapped
/// identifier, and both are separate slots.
fn children(list: Node, src: &[u8]) -> Vec<CInitItem> {
    let mut out = Vec::new();
    let mut c = list.walk();
    for n in list.named_children(&mut c) {
        if n.kind() == "ERROR" {
            out.extend(children(n, src));
        } else {
            out.push(item(n, src));
        }
    }
    out
}

fn first_initializer(root: Node) -> Option<Node> {
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if n.kind() == "initializer_list" {
            return Some(n);
        }
        let mut c = n.walk();
        for child in n.named_children(&mut c) {
            stack.push(child);
        }
    }
    None
}

fn item(n: Node, src: &[u8]) -> CInitItem {
    let byte = n.start_byte() as u32;
    match n.kind() {
        "initializer_list" => CInitItem::List(children(n, src)),
        "initializer_pair" => {
            let mut c = n.walk();
            let designators: Vec<_> =
                n.children_by_field_name("designator", &mut c).collect();
            let Some(value) = n.child_by_field_name("value") else {
                return CInitItem::Other;
            };
            let mut out = item(value, src);
            for d in designators.into_iter().rev() {
                out = match d.kind() {
                    "field_designator" => {
                        let Some(name) = d.named_child(0) else {
                            return CInitItem::Other;
                        };
                        CInitItem::Field {
                            name: name.utf8_text(src).unwrap_or("").into(),
                            byte: d.start_byte() as u32,
                            value: Box::new(out),
                        }
                    }
                    "subscript_designator" => {
                        let Some(idx) = d.named_child(0) else {
                            return CInitItem::Other;
                        };
                        let index = match idx
                            .utf8_text(src)
                            .ok()
                            .and_then(cgg_core::indirect_c::slot_index)
                        {
                            Some(n) => CInitIndex::Literal(n),
                            None => match bare(idx, src) {
                                Some(name) => CInitIndex::Macro(name),
                                None => return CInitItem::Other,
                            },
                        };
                        CInitItem::Index {
                            index,
                            byte: d.start_byte() as u32,
                            value: Box::new(out),
                        }
                    }
                    _ => return CInitItem::Other,
                };
            }
            out
        }
        "identifier" => CInitItem::Name {
            name: n.utf8_text(src).unwrap_or("").into(),
            byte,
        },
        "pointer_expression" => {
            match n.child_by_field_name("argument").map(|a| bare(a, src)) {
                Some(Some(name)) => CInitItem::Name { name, byte },
                _ => CInitItem::Other,
            }
        }
        "parenthesized_expression" => {
            bare(n, src).map_or(CInitItem::Other, |name| CInitItem::Name { name, byte })
        }
        "call_expression" => {
            let Some(f) = n.child_by_field_name("function") else {
                return CInitItem::Other;
            };
            let Some(args) = n.child_by_field_name("arguments") else {
                return CInitItem::Other;
            };
            let inner = &args.byte_range();
            CInitItem::Macro {
                name: f.utf8_text(src).unwrap_or("").into(),
                args: String::from_utf8_lossy(
                    &src[inner.start + 1..inner.end.saturating_sub(1)],
                )
                .into_owned(),
                byte,
            }
        }
        _ => CInitItem::Other,
    }
}

fn bare(n: Node, src: &[u8]) -> Option<String> {
    let mut n = n;
    while n.kind() == "parenthesized_expression" {
        n = n.named_child(0)?;
    }
    (n.kind() == "identifier").then(|| n.utf8_text(src).ok().map(str::to_owned))?
}

#[cfg(test)]
mod tests {
    use cgg_core::facts::{CMacroDirective, FnMacro};
    use cgg_core::indirect_c::{
        CIndirectFacts, CInitDecl, CInitIndex, CInitItem, CTypeBase, CTypeRef,
    };
    use cgg_core::{FileFacts, FileId};

    fn init(items: Vec<CInitItem>) -> CInitDecl {
        CInitDecl {
            recv: CTypeRef {
                base: CTypeBase::Alias("T".into()),
                stars: 0,
            },
            site_byte: 2,
            items,
            ..Default::default()
        }
    }

    #[test]
    fn object_and_function_macros_splice_their_lists_in_place() {
        let mut facts = FileFacts::new(FileId(0), std::path::PathBuf::from("a.c"), "c");
        facts.fn_macros.push(FnMacro {
            name: "FILL".into(),
            params: vec!["a".into(), "b".into()],
            body: "{a, b}".into(),
            start_byte: 1,
            ..Default::default()
        });
        facts.c_macro_directives.push(CMacroDirective::Object {
            name: "SLOTS".into(),
            byte: 1,
            value: "{first, second}".into(),
        });
        let mut cf = CIndirectFacts::default();
        cf.initializers = vec![
            init(vec![CInitItem::Macro {
                name: "FILL".into(),
                args: "one, two".into(),
                byte: 3,
            }]),
            init(vec![
                CInitItem::Name {
                    name: "SLOTS".into(),
                    byte: 3,
                },
                CInitItem::Name {
                    name: "finish".into(),
                    byte: 9,
                },
            ]),
            init(vec![CInitItem::Index {
                index: CInitIndex::Macro("N".into()),
                byte: 3,
                value: Box::new(CInitItem::Name {
                    name: "fn".into(),
                    byte: 4,
                }),
            }]),
        ];
        facts.c_macro_directives.push(CMacroDirective::Object {
            name: "N".into(),
            byte: 1,
            value: "2".into(),
        });
        facts.c_indirect = Some(Box::new(cf));
        let mut files = vec![&mut facts];
        crate::plugins::c_macro::expand(
            &mut files,
            &crate::ExtractCtx::plain().with_indirect_calls(true),
        );
        let out = &files[0].c_indirect.as_ref().unwrap().initializers;
        assert_eq!(out.len(), 3);
        assert!(matches!(&out[0].items[0], CInitItem::List(items) if items.len() == 2));
        assert!(matches!(&out[1].items[0], CInitItem::List(items) if items.len() == 2));
        assert!(
            matches!(&out[1].items[1], CInitItem::Name { name, .. } if name == "finish")
        );
        assert!(matches!(
            &out[2].items[0],
            CInitItem::Index {
                index: CInitIndex::Literal(2),
                ..
            }
        ));
    }

    #[test]
    fn an_unresolvable_macro_stays_a_name() {
        let mut facts = FileFacts::new(FileId(0), std::path::PathBuf::from("a.c"), "c");
        let mut cf = CIndirectFacts::default();
        cf.initializers = vec![init(vec![CInitItem::Name {
            name: "plain".into(),
            byte: 3,
        }])];
        facts.c_indirect = Some(Box::new(cf));
        let mut files = vec![&mut facts];
        crate::plugins::c_macro::expand(
            &mut files,
            &crate::ExtractCtx::plain().with_indirect_calls(true),
        );
        let out = &files[0].c_indirect.as_ref().unwrap().initializers;
        assert!(
            matches!(&out[0].items[0], CInitItem::Name { name, .. } if name == "plain")
        );
    }
}
