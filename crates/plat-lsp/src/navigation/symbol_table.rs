use crate::utils::span_to_range;
use plat_ast::Program;
use std::collections::HashMap;
use tower_lsp::lsp_types::{Range, Url};

/// Symbol definition information
#[derive(Debug, Clone)]
pub struct SymbolDefinition {
    pub uri: Url,
    pub range: Range,
}

/// Symbol table mapping names to definitions
#[derive(Debug)]
pub struct SymbolTable {
    symbols: HashMap<String, SymbolDefinition>,
    source: String,
}

impl SymbolTable {
    pub fn new() -> Self {
        Self {
            symbols: HashMap::new(),
            source: String::new(),
        }
    }

    pub fn build_from_ast(&mut self, program: &Program, uri: Url) {
        // Register functions
        for func in &program.functions {
            let range = span_to_range(&self.source, &func.span);
            self.symbols.insert(
                func.name.clone(),
                SymbolDefinition {
                    uri: uri.clone(),
                    range,
                },
            );
        }

        // Register classes
        for class in &program.classes {
            let range = span_to_range(&self.source, &class.span);
            self.symbols.insert(
                class.name.clone(),
                SymbolDefinition {
                    uri: uri.clone(),
                    range,
                },
            );

            // Register methods (with class prefix)
            for method in &class.methods {
                let method_name = format!("{}::{}", class.name, method.name);
                let range = span_to_range(&self.source, &method.span);
                self.symbols.insert(
                    method_name,
                    SymbolDefinition {
                        uri: uri.clone(),
                        range,
                    },
                );
            }
        }

        // Register enums
        for enum_decl in &program.enums {
            let range = span_to_range(&self.source, &enum_decl.span);
            self.symbols.insert(
                enum_decl.name.clone(),
                SymbolDefinition {
                    uri: uri.clone(),
                    range,
                },
            );

            // Register enum variants
            for variant in &enum_decl.variants {
                let variant_name = format!("{}::{}", enum_decl.name, variant.name);
                let range = span_to_range(&self.source, &variant.span);
                self.symbols.insert(
                    variant_name,
                    SymbolDefinition {
                        uri: uri.clone(),
                        range,
                    },
                );
            }
        }

        // Register test functions
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                let range = span_to_range(&self.source, &func.span);
                self.symbols.insert(
                    func.name.clone(),
                    SymbolDefinition {
                        uri: uri.clone(),
                        range,
                    },
                );
            }
        }

        // Register benchmark functions
        for bench_block in &program.bench_blocks {
            for func in &bench_block.functions {
                let range = span_to_range(&self.source, &func.span);
                self.symbols.insert(
                    func.name.clone(),
                    SymbolDefinition {
                        uri: uri.clone(),
                        range,
                    },
                );
            }
        }
    }

    pub fn set_source(&mut self, source: String) {
        self.source = source;
    }

    pub fn lookup(&self, name: &str) -> Option<&SymbolDefinition> {
        self.symbols.get(name)
    }
}
