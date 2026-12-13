//! A standalone field-wrapper invocation in an included function body sees
//! macros from the including source, not the template as a translation unit.
use super::*;
use cgg_core::indirect_c::{CIncludedFieldSite, CTypeBase};

pub(super) fn collect(
    files: &mut [&mut FileFacts],
    index: &Index<'_>,
    parser: &mut Parser,
) {
    for inc in 0..files.len() {
        let Some(config) = files[inc].c_indirect.as_deref() else {
            continue;
        };
        if config.include_active.is_empty() {
            continue;
        }
        let mut found = Vec::new();
        for include in &index.includes[inc] {
            if config.include_active.get(&include.byte) != Some(&true) {
                continue;
            }
            let Some(tpl) = include.file else { continue };
            let f = &files[tpl];
            let Some(facts) = f.c_indirect.as_deref() else {
                continue;
            };
            if !f.definitions.iter().any(|d| d.template.is_some()) {
                continue;
            }
            for call in &facts.macro_calls {
                let Some(owner) = call.included_owner else {
                    continue;
                };
                if !f
                    .definitions
                    .iter()
                    .any(|d| d.start_byte == owner && d.template.is_some())
                    || index.includes[tpl].iter().any(|i| i.byte < call.site_byte)
                    || index
                        .lookup(tpl, call.site_byte, &call.macro_name)
                        .is_some()
                {
                    continue;
                }
                let Some(Binding::Function(id)) =
                    index.lookup(inc, include.byte, &call.macro_name)
                else {
                    continue;
                };
                let m = &index.macros[id.0][id.1];
                if m.conditional || m.variadic || m.params.len() != call.args.len() {
                    continue;
                }
                let Some((position, field)) = forwarded_member(m, parser) else {
                    continue;
                };
                let Some(a) = call
                    .actuals
                    .iter()
                    .find(|a| a.position as usize == position)
                else {
                    continue;
                };
                if a.projection.is_some() || a.address_of {
                    continue;
                }
                let recv = &call.args[position];
                if !super::super::super::template_instances::is_ident(recv) {
                    continue;
                }
                let typename = match &a.recv.base {
                    CTypeBase::Alias(name) | CTypeBase::Tag { name, .. } => name,
                    _ => continue,
                };
                if [typename.as_str(), recv, &field].iter().any(|name| {
                    [
                        index.lookup(inc, include.byte, name),
                        index.lookup(tpl, call.site_byte, name),
                    ]
                    .into_iter()
                    .any(|b| matches!(b, Some(Binding::Function(_) | Binding::Blocked)))
                }) {
                    continue;
                }
                // A real declaration must already be visible to the macro
                // header and not redeclared by the template. Don't borrow a
                // same-named type from another TU or a later include.
                let declares = |file: usize, byte: u32| {
                    files[file].c_indirect.as_deref().is_some_and(|cf| {
                        match &a.recv.base {
                            CTypeBase::Alias(n) => cf
                                .typedefs
                                .iter()
                                .any(|t| t.name == *n && t.decl_byte < byte),
                            CTypeBase::Tag { name, union } => {
                                cf.aggregates.iter().any(|t| {
                                    t.tag == *name
                                        && t.union == *union
                                        && t.decl_byte < byte
                                })
                            }
                            _ => false,
                        }
                    })
                };
                if declares(tpl, call.site_byte)
                    || !(declares(id.0, m.start_byte)
                        || index.includes[id.0].iter().any(|i| {
                            i.byte < m.start_byte
                                && !i.conditional
                                && i.file.is_some_and(|h| declares(h, u32::MAX))
                        }))
                {
                    continue;
                }
                found.push(CIncludedFieldSite {
                    template: f.path.clone(),
                    include_byte: include.byte,
                    owner_byte: owner,
                    macro_file: files[id.0].path.clone(),
                    macro_byte: m.start_byte,
                    site: CFieldSite {
                        recv: a.recv.clone(),
                        field,
                        arrow: true,
                        macro_name: Some(call.macro_name.clone()),
                        site_line: call.site_line,
                        site_byte: call.site_byte,
                        ..Default::default()
                    },
                });
            }
        }
        files[inc].c_indirect.as_deref_mut().unwrap().included_sites = found;
    }
}

/// Exactly `(formal->field)(formals...)`; no other macro name, control
/// expression or nested call can change which slot is invoked.
fn forwarded_member(m: &FnMacro, parser: &mut Parser) -> Option<(usize, String)> {
    let (tree, text) = body_tree(m, parser)?;
    let stmt = sole_named_child(body_node(&tree)?)?;
    let call = unwrap_parens(sole_named_child(stmt)?);
    if stmt.kind() != "expression_statement" || call.kind() != "call_expression" {
        return None;
    }
    let member = unwrap_parens(call.child_by_field_name("function")?);
    if member.kind() != "field_expression"
        || &text[member.child_by_field_name("operator")?.byte_range()] != "->"
    {
        return None;
    }
    let formal = |node: Node| {
        let n = unwrap_parens(node);
        (n.kind() == "identifier")
            .then(|| m.params.iter().position(|p| p == &text[n.byte_range()]))
            .flatten()
    };
    let position = formal(member.child_by_field_name("argument")?)?;
    let field = &text[member.child_by_field_name("field")?.byte_range()];
    let args = call.child_by_field_name("arguments")?;
    if m.params.iter().any(|p| p == field)
        || !args
            .named_children(&mut args.walk())
            .all(|n| n.kind() == "comment" || formal(n).is_some())
    {
        return None;
    }
    Some((position, field.to_owned()))
}
