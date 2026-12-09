//! Tree-sitter AST symbol, call-graph, and cAST syntax-boundary chunk extractor (`v2.5`).

use std::collections::HashSet;
use std::path::Path;

use tree_sitter::{Language, Node, Parser};
use vos_core::{SymbolEdgeInput, SymbolInput, SymbolKind};

use crate::chunk_text;

pub(crate) struct AstExtraction {
    pub symbols: Vec<SymbolInput>,
    pub edges: Vec<SymbolEdgeInput>,
    pub chunks: Vec<String>,
}

#[derive(Clone, Copy)]
enum AstLang {
    Rust,
    TypeScript,
    Python,
    Go,
    C,
}

fn detect_ast_lang(path: &Path) -> Option<(AstLang, Language)> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)?;
    match ext.as_str() {
        "rs" => Some((AstLang::Rust, tree_sitter_rust::LANGUAGE.into())),
        "ts" | "js" | "mjs" | "cjs" => Some((
            AstLang::TypeScript,
            tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        )),
        "tsx" | "jsx" => Some((
            AstLang::TypeScript,
            tree_sitter_typescript::LANGUAGE_TSX.into(),
        )),
        "py" => Some((AstLang::Python, tree_sitter_python::LANGUAGE.into())),
        "go" => Some((AstLang::Go, tree_sitter_go::LANGUAGE.into())),
        "c" | "h" => Some((AstLang::C, tree_sitter_c::LANGUAGE.into())),
        _ => None,
    }
}

/// Parses supported languages with Tree-sitter to produce symbols, call edges, and cAST chunks.
pub(crate) fn extract_ast(path: &Path, text: &str, max_chunk_chars: usize) -> Option<AstExtraction> {
    if text.trim().is_empty() {
        return None;
    }
    let (lang, ts_lang) = detect_ast_lang(path)?;
    let mut parser = Parser::new();
    parser.set_language(&ts_lang).ok()?;
    let tree = parser.parse(text, None)?;
    let root = tree.root_node();

    let mut symbols = Vec::new();
    let mut edges = Vec::new();
    let mut seen_edges = HashSet::new();
    collect_ast_nodes(
        lang,
        root,
        text.as_bytes(),
        None,
        &mut symbols,
        &mut edges,
        &mut seen_edges,
    );

    let chunks = build_cast_chunks(root, text, max_chunk_chars);
    Some(AstExtraction {
        symbols,
        edges,
        chunks,
    })
}

fn collect_ast_nodes(
    lang: AstLang,
    node: Node<'_>,
    src: &[u8],
    current_scope: Option<&str>,
    symbols: &mut Vec<SymbolInput>,
    edges: &mut Vec<SymbolEdgeInput>,
    seen_edges: &mut HashSet<(String, String, &'static str)>,
) {
    let mut next_scope = current_scope.map(str::to_string);

    if let Some((sym, pushes_scope)) = extract_symbol_node(lang, node, src) {
        if lang_is_impl_trait_edge(lang, node, src, edges, seen_edges) {
            // recorded impl edge
        }
        if pushes_scope {
            next_scope = Some(sym.name.clone());
        }
        symbols.push(sym);
    }

    if let Some(scope_name) = current_scope.or(next_scope.as_deref())
        && is_call_node(lang, node.kind())
        && let Some(callee) = extract_callee_name(lang, node, src)
        && callee != scope_name
        && callee.len() >= 2
        && seen_edges.insert((scope_name.to_string(), callee.clone(), "calls"))
    {
        edges.push(SymbolEdgeInput {
            from_symbol: scope_name.to_string(),
            to_symbol: callee,
            edge_kind: "calls".to_string(),
            line_no: node.start_position().row + 1,
        });
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_ast_nodes(
            lang,
            child,
            src,
            next_scope.as_deref(),
            symbols,
            edges,
            seen_edges,
        );
    }
}

fn extract_symbol_node(lang: AstLang, node: Node<'_>, src: &[u8]) -> Option<(SymbolInput, bool)> {
    let k = node.kind();
    let (sym_kind, pushes_scope) = match (lang, k) {
        (AstLang::Rust, "function_item") => (SymbolKind::Fn, true),
        (AstLang::Rust, "struct_item") => (SymbolKind::Struct, false),
        (AstLang::Rust, "enum_item") => (SymbolKind::Enum, false),
        (AstLang::Rust, "trait_item") => (SymbolKind::Trait, true),
        (AstLang::Rust, "impl_item") => (SymbolKind::Impl, true),
        (AstLang::Rust, "mod_item") => (SymbolKind::Mod, true),
        (AstLang::Rust, "type_item") => (SymbolKind::Type, false),
        (AstLang::Rust, "const_item") => (SymbolKind::Const, false),

        (AstLang::TypeScript, "function_declaration") => (SymbolKind::Fn, true),
        (AstLang::TypeScript, "method_definition") => (SymbolKind::Fn, true),
        (AstLang::TypeScript, "class_declaration") => (SymbolKind::Class, true),
        (AstLang::TypeScript, "interface_declaration") => (SymbolKind::Trait, false),
        (AstLang::TypeScript, "type_alias_declaration") => (SymbolKind::Type, false),

        (AstLang::Python, "function_definition") => (SymbolKind::Fn, true),
        (AstLang::Python, "class_definition") => (SymbolKind::Class, true),

        (AstLang::Go, "function_declaration") => (SymbolKind::Fn, true),
        (AstLang::Go, "method_declaration") => (SymbolKind::Fn, true),
        (AstLang::Go, "type_spec") => (SymbolKind::Type, false),

        (AstLang::C, "function_definition") => (SymbolKind::Fn, true),
        (AstLang::C, "struct_specifier") => (SymbolKind::Struct, false),
        (AstLang::C, "enum_specifier") => (SymbolKind::Enum, false),
        _ => return None,
    };

    let name = extract_node_name(lang, node, src)?;
    let raw = node.utf8_text(src).ok()?;
    let sig = first_signature_line(raw);
    if sig.is_empty() {
        return None;
    }

    Some((
        SymbolInput {
            name,
            kind: sym_kind,
            signature: sig,
            start_line: node.start_position().row + 1,
            end_line: node.end_position().row + 1,
        },
        pushes_scope,
    ))
}

fn extract_node_name(lang: AstLang, node: Node<'_>, src: &[u8]) -> Option<String> {
    if let Some(name_node) = node.child_by_field_name("name") {
        let text = name_node.utf8_text(src).ok()?.trim();
        if !text.is_empty() {
            return Some(text.to_string());
        }
    }
    if matches!(lang, AstLang::Rust)
        && node.kind() == "impl_item"
        && let Some(ty) = node.child_by_field_name("type")
    {
        let text = ty.utf8_text(src).ok()?.trim();
        let clean = text.split('<').next().unwrap_or(text).trim();
        if !clean.is_empty() {
            return Some(clean.to_string());
        }
    }
    if matches!(lang, AstLang::C)
        && node.kind() == "function_definition"
        && let Some(decl) = node.child_by_field_name("declarator")
    {
        let text = decl.utf8_text(src).ok()?;
        let head = text
            .split('(')
            .next()?
            .split_whitespace()
            .last()?
            .trim_start_matches('*');
        if !head.is_empty() {
            return Some(head.to_string());
        }
    }
    None
}

fn lang_is_impl_trait_edge(
    lang: AstLang,
    node: Node<'_>,
    src: &[u8],
    edges: &mut Vec<SymbolEdgeInput>,
    seen: &mut HashSet<(String, String, &'static str)>,
) -> bool {
    if !matches!(lang, AstLang::Rust) || node.kind() != "impl_item" {
        return false;
    }
    let Some(tr_node) = node.child_by_field_name("trait") else {
        return false;
    };
    let Some(ty_node) = node.child_by_field_name("type") else {
        return false;
    };
    let (Ok(tr), Ok(ty)) = (tr_node.utf8_text(src), ty_node.utf8_text(src)) else {
        return false;
    };
    let tr_clean = tr.split('<').next().unwrap_or(tr).rsplit("::").next().unwrap_or("").trim();
    let ty_clean = ty.split('<').next().unwrap_or(ty).rsplit("::").next().unwrap_or("").trim();
    if !tr_clean.is_empty()
        && !ty_clean.is_empty()
        && seen.insert((ty_clean.to_string(), tr_clean.to_string(), "implements"))
    {
        edges.push(SymbolEdgeInput {
            from_symbol: ty_clean.to_string(),
            to_symbol: tr_clean.to_string(),
            edge_kind: "implements".to_string(),
            line_no: node.start_position().row + 1,
        });
        return true;
    }
    false
}

fn is_call_node(lang: AstLang, kind: &str) -> bool {
    match lang {
        AstLang::Python => kind == "call",
        _ => kind == "call_expression",
    }
}

fn extract_callee_name(lang: AstLang, node: Node<'_>, src: &[u8]) -> Option<String> {
    let fn_node = node.child_by_field_name("function")?;
    let raw = fn_node.utf8_text(src).ok()?.trim();
    if raw.is_empty() {
        return None;
    }
    let clean = match lang {
        AstLang::Rust => raw
            .rsplit("::")
            .next()
            .unwrap_or(raw)
            .rsplit('.')
            .next()
            .unwrap_or(raw)
            .split('<')
            .next()
            .unwrap_or(raw),
        _ => raw.rsplit('.').next().unwrap_or(raw),
    }
    .trim();

    if clean.is_empty() || !clean.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return None;
    }
    Some(clean.to_string())
}

fn first_signature_line(raw: &str) -> String {
    let line = raw
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("//"))
        .unwrap_or("")
        .trim_end_matches('{')
        .trim();
    if line.chars().count() > 140 {
        let mut s: String = line.chars().take(137).collect();
        s.push_str("...");
        s
    } else {
        line.to_string()
    }
}

/// Builds syntax-boundary chunks (`cAST`): groups whole top-level AST nodes up to `max_chars`.
fn build_cast_chunks(root: Node<'_>, text: &str, max_chars: usize) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut cursor = root.walk();
    let mut saw_children = false;

    for child in root.children(&mut cursor) {
        saw_children = true;
        let Ok(piece) = child.utf8_text(text.as_bytes()) else {
            continue;
        };
        let trimmed = piece.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.len() > max_chars {
            if !current.trim().is_empty() {
                chunks.push(std::mem::take(&mut current));
            }
            chunks.extend(chunk_text(trimmed, max_chars));
            continue;
        }
        if !current.is_empty() && current.len() + trimmed.len() + 1 > max_chars {
            chunks.push(std::mem::take(&mut current));
        }
        if !current.is_empty() {
            current.push('\n');
        }
        current.push_str(trimmed);
    }

    if !current.trim().is_empty() {
        chunks.push(current);
    }
    if !saw_children || chunks.is_empty() {
        return chunk_text(text, max_chars);
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_sitter_extracts_rust_go_python_symbols_call_edges_and_cast_chunks() {
        let rust_src = r#"
pub trait Runner { fn run(&self); }
pub struct Worker;
impl Runner for Worker {
    fn run(&self) { helper_work(); }
}
fn helper_work() {}
"#;
        let rs = extract_ast(Path::new("src/worker.rs"), rust_src, 1000).unwrap();
        assert!(rs.symbols.iter().any(|s| s.name == "Runner" && s.kind == SymbolKind::Trait));
        assert!(rs.edges.iter().any(|e| e.from_symbol == "run" && e.to_symbol == "helper_work" && e.edge_kind == "calls"));
        assert!(rs.edges.iter().any(|e| e.from_symbol == "Worker" && e.to_symbol == "Runner" && e.edge_kind == "implements"));
        assert!(!rs.chunks.is_empty());

        let go_src = "package main\nfunc helper() {}\nfunc Serve() { helper() }\n";
        let go = extract_ast(Path::new("cmd/main.go"), go_src, 1000).unwrap();
        assert!(go.symbols.iter().any(|s| s.name == "Serve"));
        assert!(go.edges.iter().any(|e| e.from_symbol == "Serve" && e.to_symbol == "helper"));

        let py_src = "class Engine:\n    def tick(self):\n        flush()\ndef flush():\n    pass\n";
        let py = extract_ast(Path::new("app/engine.py"), py_src, 1000).unwrap();
        assert!(py.symbols.iter().any(|s| s.name == "Engine" && s.kind == SymbolKind::Class));
        assert!(py.edges.iter().any(|e| e.from_symbol == "tick" && e.to_symbol == "flush"));
    }
}
