use crate::utils::{format_type_simple, offset_to_position, span_to_range};
use plat_ast::*;
use tower_lsp::lsp_types::*;

/// Helper to build document symbols (outline view) from AST
pub struct DocumentSymbolBuilder {
    source: String,
}

#[allow(deprecated)]
impl DocumentSymbolBuilder {
    pub fn new(source: &str) -> Self {
        Self {
            source: source.to_string(),
        }
    }

    /// Build document symbols from the AST
    pub fn build_symbols(&mut self, program: &Program) -> Vec<DocumentSymbol> {
        let mut symbols = Vec::new();

        // Add functions
        for func in &program.functions {
            symbols.push(self.build_function_symbol(func));
        }

        // Add classes
        for class in &program.classes {
            symbols.push(self.build_class_symbol(class));
        }

        // Add enums
        for enum_decl in &program.enums {
            symbols.push(self.build_enum_symbol(enum_decl));
        }

        // Add test blocks
        for test_block in &program.test_blocks {
            let mut test_symbols = Vec::new();
            for func in &test_block.functions {
                test_symbols.push(self.build_test_symbol(func));
            }

            // Create a container symbol for the test block
            if !test_symbols.is_empty() {
                // Use the span of the first and last test
                let first_span = &test_block.functions[0].span;
                let last_span = &test_block.functions.last().unwrap().span;
                let range = Range {
                    start: offset_to_position(&self.source, first_span.start),
                    end: offset_to_position(&self.source, last_span.end),
                };

                symbols.push(DocumentSymbol {
                    name: "test".to_string(),
                    detail: Some(format!("{} test(s)", test_symbols.len())),
                    kind: SymbolKind::MODULE,
                    range,
                    selection_range: range,
                    children: Some(test_symbols),
                    tags: None,
                    deprecated: None,
                });
            }
        }

        // Add benchmark blocks
        for bench_block in &program.bench_blocks {
            let mut bench_symbols = Vec::new();
            for func in &bench_block.functions {
                bench_symbols.push(self.build_bench_symbol(func));
            }

            // Create a container symbol for the bench block
            if !bench_symbols.is_empty() {
                let first_span = &bench_block.functions[0].span;
                let last_span = &bench_block.functions.last().unwrap().span;
                let range = Range {
                    start: offset_to_position(&self.source, first_span.start),
                    end: offset_to_position(&self.source, last_span.end),
                };

                symbols.push(DocumentSymbol {
                    name: "bench".to_string(),
                    detail: Some(format!("{} benchmark(s)", bench_symbols.len())),
                    kind: SymbolKind::MODULE,
                    range,
                    selection_range: range,
                    children: Some(bench_symbols),
                    tags: None,
                    deprecated: None,
                });
            }
        }

        symbols
    }

    fn build_function_symbol(&self, func: &Function) -> DocumentSymbol {
        let range = span_to_range(&self.source, &func.span);
        let params_str = func
            .params
            .iter()
            .map(|p| format!("{}: {}", p.name, format_type_simple(&p.ty)))
            .collect::<Vec<_>>()
            .join(", ");

        let detail = if let Some(ret_ty) = &func.return_type {
            format!("({}) -> {}", params_str, format_type_simple(ret_ty))
        } else {
            format!("({})", params_str)
        };

        DocumentSymbol {
            name: func.name.clone(),
            detail: Some(detail),
            kind: SymbolKind::FUNCTION,
            range,
            selection_range: range,
            children: None,
            tags: None,
            deprecated: None,
        }
    }

    fn build_class_symbol(&self, class: &ClassDecl) -> DocumentSymbol {
        let range = span_to_range(&self.source, &class.span);
        let mut children = Vec::new();

        // Add fields as children
        for field in &class.fields {
            let field_range = span_to_range(&self.source, &field.span);
            let field_kind = if field.is_mutable {
                "var"
            } else {
                "let"
            };

            children.push(DocumentSymbol {
                name: field.name.clone(),
                detail: Some(format!("{}: {}", field_kind, format_type_simple(&field.ty))),
                kind: SymbolKind::FIELD,
                range: field_range,
                selection_range: field_range,
                children: None,
                tags: None,
                deprecated: None,
            });
        }

        // Add methods as children
        for method in &class.methods {
            children.push(self.build_method_symbol(method));
        }

        let detail = if let Some(parent) = &class.parent_class {
            format!("extends {}", parent)
        } else {
            String::new()
        };

        DocumentSymbol {
            name: class.name.clone(),
            detail: if detail.is_empty() { None } else { Some(detail) },
            kind: SymbolKind::CLASS,
            range,
            selection_range: range,
            children: if children.is_empty() { None } else { Some(children) },
            tags: None,
            deprecated: None,
        }
    }

    fn build_method_symbol(&self, method: &Function) -> DocumentSymbol {
        let range = span_to_range(&self.source, &method.span);
        let params_str = method
            .params
            .iter()
            .filter(|p| p.name != "self")
            .map(|p| format!("{}: {}", p.name, format_type_simple(&p.ty)))
            .collect::<Vec<_>>()
            .join(", ");

        let mut modifiers = Vec::new();
        if method.is_virtual {
            modifiers.push("virtual");
        }
        if method.is_override {
            modifiers.push("override");
        }

        let detail = if let Some(ret_ty) = &method.return_type {
            if modifiers.is_empty() {
                format!("({}) -> {}", params_str, format_type_simple(ret_ty))
            } else {
                format!("{} ({}) -> {}", modifiers.join(" "), params_str, format_type_simple(ret_ty))
            }
        } else {
            if modifiers.is_empty() {
                format!("({})", params_str)
            } else {
                format!("{} ({})", modifiers.join(" "), params_str)
            }
        };

        DocumentSymbol {
            name: method.name.clone(),
            detail: Some(detail),
            kind: SymbolKind::METHOD,
            range,
            selection_range: range,
            children: None,
            tags: None,
            deprecated: None,
        }
    }

    fn build_enum_symbol(&self, enum_decl: &EnumDecl) -> DocumentSymbol {
        let range = span_to_range(&self.source, &enum_decl.span);
        let mut children = Vec::new();

        // Add variants as children
        for variant in &enum_decl.variants {
            let variant_range = span_to_range(&self.source, &variant.span);
            let detail = if variant.fields.is_empty() {
                None
            } else {
                let fields_str = variant
                    .fields
                    .iter()
                    .map(|f| format_type_simple(f))
                    .collect::<Vec<_>>()
                    .join(", ");
                Some(format!("({})", fields_str))
            };

            children.push(DocumentSymbol {
                name: variant.name.clone(),
                detail,
                kind: SymbolKind::ENUM_MEMBER,
                range: variant_range,
                selection_range: variant_range,
                children: None,
                tags: None,
                deprecated: None,
            });
        }

        // Add enum methods as children
        for method in &enum_decl.methods {
            children.push(self.build_method_symbol(method));
        }

        DocumentSymbol {
            name: enum_decl.name.clone(),
            detail: Some(format!("{} variant(s)", enum_decl.variants.len())),
            kind: SymbolKind::ENUM,
            range,
            selection_range: range,
            children: if children.is_empty() { None } else { Some(children) },
            tags: None,
            deprecated: None,
        }
    }

    fn build_test_symbol(&self, func: &Function) -> DocumentSymbol {
        let range = span_to_range(&self.source, &func.span);
        DocumentSymbol {
            name: func.name.clone(),
            detail: Some("test".to_string()),
            kind: SymbolKind::FUNCTION,
            range,
            selection_range: range,
            children: None,
            tags: None,
            deprecated: None,
        }
    }

    fn build_bench_symbol(&self, func: &Function) -> DocumentSymbol {
        let range = span_to_range(&self.source, &func.span);
        DocumentSymbol {
            name: func.name.clone(),
            detail: Some("benchmark".to_string()),
            kind: SymbolKind::FUNCTION,
            range,
            selection_range: range,
            children: None,
            tags: None,
            deprecated: None,
        }
    }
}
