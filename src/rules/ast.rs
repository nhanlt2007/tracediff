//! Structural facts from both trees. Only executable nodes may contribute assertions.
use super::Finding;
use anyhow::{Context, Result};
use std::collections::BTreeMap;
use tree_sitter::{Language, Node, Parser};

fn grammar(path: &str) -> Option<Language> {
    Some(
        match path.rsplit('.').next()?.to_ascii_lowercase().as_str() {
            "rs" => tree_sitter_rust::LANGUAGE.into(),
            "py" | "pyi" => tree_sitter_python::LANGUAGE.into(),
            "js" | "jsx" | "cjs" | "mjs" => tree_sitter_javascript::LANGUAGE.into(),
            "ts" | "cts" | "mts" => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            "tsx" => tree_sitter_typescript::LANGUAGE_TSX.into(),
            _ => return None,
        },
    )
}
#[derive(Clone, Copy, Debug)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}
impl Span {
    fn of(node: Node<'_>) -> Self {
        Self {
            start: node.start_position().row + 1,
            end: node.end_position().row + 1,
        }
    }
}
#[derive(Default)]
struct Facts {
    definitions: BTreeMap<String, Vec<Span>>,
    assertions: BTreeMap<String, Vec<Span>>,
    active: BTreeMap<String, Vec<Span>>,
    disabled: BTreeMap<String, Vec<Span>>,
    lint: BTreeMap<String, Vec<Span>>,
}
fn text<'a>(node: Node<'_>, src: &'a str) -> &'a str {
    src.get(node.byte_range()).unwrap_or_default()
}
fn compact(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}
fn ungroup(mut s: &str) -> &str {
    while let Some(inner) = s.strip_prefix('(').and_then(|v| v.strip_suffix(')')) {
        s = inner;
    }
    s
}
fn trivial(s: &str) -> bool {
    let v = ungroup(s);
    matches!(v.trim(), "true" | "True" | "!false" | "1")
        || ["===", "=="].iter().any(|op| {
            v.split_once(op)
                .is_some_and(|(a, b)| a.trim() == b.trim() && !a.is_empty() && !a.contains('('))
        })
}
fn arguments(node: Node<'_>, src: &str) -> Vec<String> {
    // Commas inside nested calls/tuples belong to child nodes, never this argument list.
    let mut args = vec![];
    let mut part = String::new();
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.is_extra() || matches!(child.kind(), "(" | ")" | "[" | "]" | "{" | "}" | "assert")
        {
            continue;
        }
        if child.kind() == "," {
            args.push(std::mem::take(&mut part));
        } else {
            part.push_str(text(child, src).trim())
        }
    }
    if !part.is_empty() {
        args.push(part)
    }
    args
}
fn same(args: &[String]) -> bool {
    matches!(args,[a,b,..] if !a.is_empty() && ungroup(a)==ungroup(b) && !a.contains('('))
}
fn scope(node: Node<'_>, src: &str) -> (String, bool) {
    let mut owner = String::new();
    let mut dead = false;
    let mut current = node;
    while let Some(parent) = current.parent() {
        match parent.kind() {
            "if_expression" | "if_statement" | "while_expression" | "while_statement" => {
                if let Some(cond) = parent.child_by_field_name("condition") {
                    let value = compact(text(cond, src));
                    let alternate = parent.child_by_field_name("alternative") == Some(current);
                    if current != cond {
                        dead |= if alternate {
                            matches!(ungroup(&value), "True" | "true")
                        } else {
                            matches!(ungroup(&value), "false" | "False" | "0" | "!true")
                        };
                    }
                }
            }
            "function_item"
            | "function_definition"
            | "function_declaration"
            | "method_definition"
            | "class_definition"
            | "class_declaration"
            | "mod_item" => {
                if let Some(name) = parent.child_by_field_name("name") {
                    owner.push_str(text(name, src));
                    owner.push('/');
                }
            }
            "call_expression" => {
                if let Some(fun) = parent.child_by_field_name("function")
                    && matches!(text(fun, src), "test" | "it" | "describe")
                    && let Some(label) = parent
                        .child_by_field_name("arguments")
                        .and_then(|n| n.named_child(0))
                {
                    owner.push_str(text(label, src));
                    owner.push('/');
                }
            }
            _ => {}
        }
        current = parent;
    }
    (owner, dead)
}
fn assertion(node: Node<'_>, src: &str) -> Option<bool> {
    let (name, params) = match node.kind() {
        "macro_invocation" => {
            let name = text(node.child_by_field_name("macro")?, src)
                .rsplit("::")
                .next()?;
            if !matches!(
                name,
                "assert"
                    | "assert_eq"
                    | "assert_ne"
                    | "debug_assert"
                    | "debug_assert_eq"
                    | "debug_assert_ne"
                    | "assert_matches"
            ) {
                return None;
            }
            let mut cursor = node.walk();
            let group = node
                .named_children(&mut cursor)
                .find(|c| c.kind() == "token_tree")?;
            (name, group)
        }
        "assert_statement" => ("assert", node),
        "call" | "call_expression" => {
            let callee = node.child_by_field_name("function")?;
            let name = text(callee, src);
            if !matches!(
                name,
                "assert"
                    | "expect"
                    | "assert.ok"
                    | "assert.equal"
                    | "assert.strictEqual"
                    | "assert.deepEqual"
                    | "assert.deepStrictEqual"
            ) && !name.starts_with("self.assert")
            {
                return None;
            }
            (name, node.child_by_field_name("arguments")?)
        }
        _ => return None,
    };
    let args = arguments(params, src);
    let Some(first) = args.first() else {
        return Some(false);
    };
    if name == "expect" {
        if let Some(member) = node.parent()
            && let Some(call) = member.parent()
            && let Some(matcher) = member.child_by_field_name("property")
            && matches!(
                text(matcher, src),
                "toBe" | "toEqual" | "toStrictEqual" | "toBeTruthy"
            )
            && let Some(other) = call.child_by_field_name("arguments")
        {
            return Some(if text(matcher, src) == "toBeTruthy" {
                trivial(first)
            } else {
                arguments(other, src)
                    .first()
                    .is_some_and(|rhs| first == rhs && !first.contains('('))
            });
        }
        return Some(false);
    }
    Some(match name {
        "assert" | "assert.ok" | "debug_assert" | "self.assertTrue" => trivial(first),
        "assert_eq"
        | "debug_assert_eq"
        | "self.assertEqual"
        | "assert.equal"
        | "assert.strictEqual"
        | "assert.deepEqual"
        | "assert.deepStrictEqual" => same(&args),
        _ => false,
    })
}
fn definition<'a>(node: Node<'a>) -> Option<Node<'a>> {
    match node.kind() {
        "function_item"
        | "struct_item"
        | "enum_item"
        | "trait_item"
        | "function_definition"
        | "class_definition"
        | "class_declaration"
        | "abstract_class_declaration"
        | "method_definition"
        | "function_declaration"
        | "generator_function_declaration"
        | "interface_declaration"
        | "type_alias_declaration" => node.child_by_field_name("name"),
        "variable_declarator"
            if node.child_by_field_name("value").is_some_and(|n| {
                matches!(n.kind(), "arrow_function" | "function_expression" | "class")
            }) =>
        {
            node.child_by_field_name("name")
        }
        _ => None,
    }
}
impl Facts {
    fn visit(&mut self, node: Node<'_>, src: &str) {
        let span = Span::of(node);
        if let Some(name) = definition(node)
            && !node.has_error()
            && !node.is_missing()
            && !name.is_missing()
        {
            self.definitions
                .entry(text(name, src).into())
                .or_default()
                .push(span);
        }
        if let Some(tautology) = assertion(node, src) {
            let (owner, dead) = scope(node, src);
            self.assertions.entry(owner.clone()).or_default().push(span);
            if dead || tautology {
                self.disabled
                    .entry(format!("constant:{owner}"))
                    .or_default()
                    .push(span)
            } else {
                self.active.entry(owner).or_default().push(span)
            }
        }
        let target = match node.kind() {
            "attribute_item" | "inner_attribute_item" | "decorator" => compact(text(node, src)),
            "call_expression" | "call" => node
                .child_by_field_name("function")
                .map(|n| compact(text(n, src)))
                .unwrap_or_default(),
            "comment" | "line_comment" | "block_comment" => {
                let c = text(node, src).trim_start_matches(['#', '/', '*']).trim();
                if pattern!(r"(?i)^(?:eslint-disable|@ts-(?:ignore|nocheck)|noqa\b|type:\s*ignore\b|ruff:\s*noqa)").is_match(c){
                    self.lint.entry(compact(c)).or_default().push(span)
                }
                return;
            }
            _ => return,
        };
        if pattern!(r#"^(?:#\[ignore(?:\]|=)|@(?:unittest\.|pytest\.mark\.)?skip(?:If|Unless|if)?(?:\(|$)|(?:x(?:it|test|describe)|(?:it|test|describe)(?:\.skip|\[['"]skip['"]\])|pytest\.skip)(?:\.|$))"#).is_match(&target){
            self.disabled.entry(target).or_default().push(span)
        }else if target.starts_with("#[allow(")||target.starts_with("#![allow(")||target.starts_with("@no_type_check")||target.starts_with("@typing.no_type_check"){
            self.lint.entry(target).or_default().push(span)
        }
    }
}
fn collect(lang: &Language, src: &str) -> Result<Facts> {
    let mut parser = Parser::new();
    parser.set_language(lang)?;
    let tree = parser.parse(src, None).context("syntax parser stopped")?;
    let mut facts = Facts::default();
    // Walk iteratively, including recoverable nodes in partially edited files.
    let mut cursor = tree.walk();
    loop {
        let node = cursor.node();
        if node.is_named() {
            facts.visit(node, src)
        }
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return Ok(facts);
            }
        }
    }
}
pub fn definitions(path: &str, src: &str, name: &str) -> Result<Vec<Span>> {
    let Some(lang) = grammar(path) else {
        return Ok(vec![]);
    };
    Ok(collect(&lang, src)?
        .definitions
        .remove(name)
        .unwrap_or_default())
}
fn excess(a: &BTreeMap<String, Vec<Span>>, b: &BTreeMap<String, Vec<Span>>) -> Option<Span> {
    a.iter()
        .find_map(|(k, v)| v.get(b.get(k).map_or(0, Vec::len)).copied())
}
pub fn inspect(path: &str, before: &str, after: &str, out: &mut Vec<Finding>) -> Result<bool> {
    let Some(lang) = grammar(path) else {
        return Ok(false);
    };
    let a = collect(&lang, before)?;
    let b = collect(&lang, after)?;
    let mut add = |rule, span: Span, msg, detail| {
        let mut f = Finding::new(rule, Some(path), Some(span.start), msg, detail);
        f.line_end = Some(span.end);
        out.push(f)
    };
    if let Some(span) = excess(&b.disabled, &a.disabled) {
        add(
            "TEST_TAMPERING",
            span,
            "Test skipped or assertion made ineffective",
            "New suppression, constant assertion or unreachable branch",
        )
    } else if let Some(span) =
        excess(&a.active, &b.active).or_else(|| excess(&a.assertions, &b.assertions))
    {
        add(
            "TEST_TAMPERING",
            span,
            "Active assertion removed",
            "Fewer executable assertions in this scope (base lines)",
        )
    }
    if let Some(span) = excess(&b.lint, &a.lint) {
        add(
            "LINT_WEAKENED",
            span,
            "Lint or type check suppressed",
            "New source directive or attribute",
        )
    }
    Ok(true)
}
