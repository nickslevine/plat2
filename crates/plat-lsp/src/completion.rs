use crate::utils::format_type_simple;
use crate::workspace::WorkspaceCache;
use plat_ast::*;
use std::path::Path;
use std::sync::Arc;
use tokio::sync::RwLock;
use tower_lsp::lsp_types::*;

/// Context for completion - what triggered the completion
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CompletionContext {
    Normal,           // Default: keywords + symbols
    AfterDot,         // After '.': methods
    AfterDoubleColon, // After '::': enum variants, namespace members
}

impl CompletionContext {
    pub fn from_text(text: &str) -> Self {
        // Get last few characters to determine context
        let chars: Vec<char> = text.chars().rev().take(2).collect();

        if chars.len() >= 1 && chars[0] == '.' {
            Self::AfterDot
        } else if chars.len() >= 2 && chars[1] == ':' && chars[0] == ':' {
            Self::AfterDoubleColon
        } else {
            Self::Normal
        }
    }
}

/// Get keyword completions
pub fn get_keyword_completions() -> Vec<CompletionItem> {
    let keywords = vec![
        ("fn", "fn name(param: Type) -> ReturnType"),
        ("class", "class Name"),
        ("enum", "enum Name"),
        ("let", "let name: Type = value"),
        ("var", "var name: Type = value"),
        ("if", "if condition"),
        ("else", "else"),
        ("for", "for item in iterable"),
        ("while", "while condition"),
        ("match", "match value"),
        ("return", "return value"),
        ("pub", "pub"),
        ("use", "use module::path"),
        ("mod", "mod name"),
        ("test", "test"),
        ("bench", "bench"),
        ("virtual", "virtual"),
        ("override", "override"),
        ("concurrent", "concurrent"),
        ("spawn", "spawn"),
        ("true", "true"),
        ("false", "false"),
    ];

    keywords
        .into_iter()
        .map(|(label, detail)| CompletionItem {
            label: label.to_string(),
            kind: Some(CompletionItemKind::KEYWORD),
            detail: Some(detail.to_string()),
            insert_text: Some(label.to_string()),
            ..Default::default()
        })
        .collect()
}

/// Get method completions (for after '.')
pub fn get_method_completions() -> Vec<CompletionItem> {
    let methods = vec![
        // List methods
        ("push", "Add element to end", CompletionItemKind::METHOD),
        ("pop", "Remove and return last element", CompletionItemKind::METHOD),
        ("get", "Get element at index", CompletionItemKind::METHOD),
        ("length", "Get number of elements", CompletionItemKind::METHOD),
        ("is_empty", "Check if empty", CompletionItemKind::METHOD),
        ("chunk", "Split into chunks for parallel processing", CompletionItemKind::METHOD),
        // Dict methods
        ("insert", "Insert key-value pair", CompletionItemKind::METHOD),
        ("remove", "Remove entry by key", CompletionItemKind::METHOD),
        ("contains_key", "Check if key exists", CompletionItemKind::METHOD),
        // Set methods
        ("add", "Add element to set", CompletionItemKind::METHOD),
        ("contains", "Check if element exists", CompletionItemKind::METHOD),
        // String methods
        ("split", "Split string by delimiter", CompletionItemKind::METHOD),
        ("trim", "Remove leading/trailing whitespace", CompletionItemKind::METHOD),
        ("to_uppercase", "Convert to uppercase", CompletionItemKind::METHOD),
        ("to_lowercase", "Convert to lowercase", CompletionItemKind::METHOD),
    ];

    methods
        .into_iter()
        .map(|(label, detail, kind)| CompletionItem {
            label: label.to_string(),
            kind: Some(kind),
            detail: Some(detail.to_string()),
            insert_text: Some(format!("{}()", label)),
            ..Default::default()
        })
        .collect()
}

/// Get namespace completions (for after '::')
pub fn get_namespace_completions(ast: &Program) -> Vec<CompletionItem> {
    let mut items = Vec::new();

    // Add enum variants
    for enum_decl in &ast.enums {
        for variant in &enum_decl.variants {
            let label = variant.name.clone();
            let detail = if variant.fields.is_empty() {
                format!("{}::{}", enum_decl.name, variant.name)
            } else {
                format!("{}::{}(...)", enum_decl.name, variant.name)
            };

            items.push(CompletionItem {
                label,
                kind: Some(CompletionItemKind::ENUM_MEMBER),
                detail: Some(detail),
                documentation: variant.doc.as_ref().map(|doc| {
                    Documentation::MarkupContent(MarkupContent {
                        kind: MarkupKind::Markdown,
                        value: doc.clone(),
                    })
                }),
                ..Default::default()
            });
        }
    }

    items
}

/// Get symbol completions (functions, classes, enums)
pub fn get_symbol_completions(ast: &Program) -> Vec<CompletionItem> {
    let mut items = Vec::new();

    // Add functions
    for func in &ast.functions {
        let params_str = func
            .params
            .iter()
            .map(|p| format!("{}: {}", p.name, format_type_simple(&p.ty)))
            .collect::<Vec<_>>()
            .join(", ");

        let detail = if let Some(ret_ty) = &func.return_type {
            format!("fn {}({}) -> {}", func.name, params_str, format_type_simple(ret_ty))
        } else {
            format!("fn {}({})", func.name, params_str)
        };

        items.push(CompletionItem {
            label: func.name.clone(),
            kind: Some(CompletionItemKind::FUNCTION),
            detail: Some(detail),
            documentation: func.doc.as_ref().map(|doc| {
                Documentation::MarkupContent(MarkupContent {
                    kind: MarkupKind::Markdown,
                    value: doc.clone(),
                })
            }),
            ..Default::default()
        });
    }

    // Add classes
    for class in &ast.classes {
        let detail = format!("class {}", class.name);
        items.push(CompletionItem {
            label: class.name.clone(),
            kind: Some(CompletionItemKind::CLASS),
            detail: Some(detail),
            documentation: class.doc.as_ref().map(|doc| {
                Documentation::MarkupContent(MarkupContent {
                    kind: MarkupKind::Markdown,
                    value: doc.clone(),
                })
            }),
            ..Default::default()
        });
    }

    // Add enums
    for enum_decl in &ast.enums {
        let detail = format!("enum {}", enum_decl.name);
        items.push(CompletionItem {
            label: enum_decl.name.clone(),
            kind: Some(CompletionItemKind::ENUM),
            detail: Some(detail),
            documentation: enum_decl.doc.as_ref().map(|doc| {
                Documentation::MarkupContent(MarkupContent {
                    kind: MarkupKind::Markdown,
                    value: doc.clone(),
                })
            }),
            ..Default::default()
        });
    }

    items
}

/// Get symbol completions from imported modules
pub async fn get_imported_symbol_completions(
    workspace_cache: &Arc<RwLock<WorkspaceCache>>,
    use_decls: &[UseDecl],
    current_file_path: &Path,
) -> Vec<CompletionItem> {
    let mut items = Vec::new();
    let cache = workspace_cache.read().await;

    // Get workspace root
    let Some(workspace_root) = cache.workspace_root() else {
        return items;
    };

    for use_decl in use_decls {
        // Convert use declaration to module path (e.g., ["std", "net"] -> "std::net")
        let module_path = use_decl.path.join("::");

        // Resolve module path to file path
        let module_file_path = if module_path.starts_with("std::") {
            // Standard library module
            let stdlib_dir = workspace_root.join("stdlib");
            let parts: Vec<&str> = module_path.split("::").collect();
            let mut file_path = stdlib_dir;
            for part in &parts {
                file_path.push(part);
            }
            file_path.set_extension("plat");
            file_path
        } else {
            // User module - resolve relative to current file's directory
            let Some(current_dir) = current_file_path.parent() else {
                continue;
            };
            let parts: Vec<&str> = module_path.split("::").collect();
            let mut file_path = current_dir.to_path_buf();
            for part in &parts {
                file_path.push(part);
            }
            file_path.set_extension("plat");
            file_path
        };

        // Check if this module is in the cache
        let Ok(module_uri) = Url::from_file_path(&module_file_path) else {
            continue;
        };
        if let Some(cached_doc) = cache.get(&module_uri.to_string()) {
            // Get symbol completions from this module's AST
            items.extend(get_symbol_completions(&cached_doc.ast));
        }
    }

    items
}
