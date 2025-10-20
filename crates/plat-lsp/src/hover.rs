use crate::navigation::{LocalSymbolInfo, LocalSymbolKind};
use plat_ast::*;

/// Helper to build hover information from AST nodes
pub struct HoverInfoBuilder;

impl HoverInfoBuilder {
    /// Format a doc comment as markdown
    fn format_doc_comment(doc: &Option<String>) -> String {
        if let Some(doc_text) = doc {
            format!("\n\n---\n\n{}", doc_text.trim())
        } else {
            String::new()
        }
    }

    /// Find symbol information in the AST and format it as markdown
    pub fn find_symbol_info(program: &Program, symbol_name: &str) -> Option<String> {
        // Search for functions
        for func in &program.functions {
            if func.name == symbol_name {
                return Some(Self::format_function(func));
            }
        }

        // Search for classes
        for class in &program.classes {
            if class.name == symbol_name {
                return Some(Self::format_class(class));
            }

            // Search for methods
            for method in &class.methods {
                let qualified_name = format!("{}::{}", class.name, method.name);
                if qualified_name == symbol_name || method.name == symbol_name {
                    return Some(Self::format_method(&class.name, method));
                }
            }
        }

        // Search for enums
        for enum_decl in &program.enums {
            if enum_decl.name == symbol_name {
                return Some(Self::format_enum(enum_decl));
            }

            // Search for variants
            for variant in &enum_decl.variants {
                let qualified_name = format!("{}::{}", enum_decl.name, variant.name);
                if qualified_name == symbol_name || variant.name == symbol_name {
                    return Some(Self::format_variant(&enum_decl.name, variant));
                }
            }
        }

        // Search test blocks
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                if func.name == symbol_name {
                    return Some(Self::format_test_function(func));
                }
            }
        }

        // Search bench blocks
        for bench_block in &program.bench_blocks {
            for func in &bench_block.functions {
                if func.name == symbol_name {
                    return Some(Self::format_bench_function(func));
                }
            }
        }

        None
    }

    /// Format local symbol information (variables and parameters)
    pub fn format_local_symbol(symbol: &LocalSymbolInfo) -> String {
        let mut result = String::new();
        result.push_str("```plat\n");

        // Show the kind and declaration
        match symbol.kind {
            LocalSymbolKind::Parameter => {
                result.push_str(&format!("{}: {}", symbol.name, Self::format_type(&symbol.ty)));
            }
            LocalSymbolKind::LetVariable => {
                result.push_str(&format!("let {}: {}", symbol.name, Self::format_type(&symbol.ty)));
            }
            LocalSymbolKind::VarVariable => {
                result.push_str(&format!("var {}: {}", symbol.name, Self::format_type(&symbol.ty)));
            }
        }

        result.push_str("\n```\n");

        // Add description based on kind
        match symbol.kind {
            LocalSymbolKind::Parameter => {
                result.push_str(&format!("\n**Parameter**: `{}`", symbol.name));
            }
            LocalSymbolKind::LetVariable => {
                result.push_str(&format!("\n**Variable** (immutable): `{}`", symbol.name));
            }
            LocalSymbolKind::VarVariable => {
                result.push_str(&format!("\n**Variable** (mutable): `{}`", symbol.name));
            }
        }

        result
    }

    fn format_function(func: &Function) -> String {
        let mut result = String::new();
        result.push_str("```plat\n");

        // Add visibility and modifiers
        if func.is_public {
            result.push_str("pub ");
        }

        result.push_str("fn ");
        result.push_str(&func.name);
        result.push('(');

        // Parameters
        for (i, param) in func.params.iter().enumerate() {
            if i > 0 {
                result.push_str(", ");
            }
            result.push_str(&param.name);
            result.push_str(": ");
            result.push_str(&Self::format_type(&param.ty));
        }

        result.push(')');

        // Return type
        if let Some(ret_ty) = &func.return_type {
            result.push_str(" -> ");
            result.push_str(&Self::format_type(ret_ty));
        }

        result.push_str("\n```\n");
        result.push_str(&format!("\n**Function**: `{}`", func.name));

        // Add doc comment if present
        result.push_str(&Self::format_doc_comment(&func.doc));

        result
    }

    fn format_class(class: &ClassDecl) -> String {
        let mut result = String::new();
        result.push_str("```plat\n");

        if class.is_public {
            result.push_str("pub ");
        }

        result.push_str("class ");
        result.push_str(&class.name);

        if let Some(parent) = &class.parent_class {
            result.push_str(" extends ");
            result.push_str(parent);
        }

        result.push_str("\n```\n");
        result.push_str(&format!("\n**Class**: `{}`", class.name));

        // Add doc comment if present
        result.push_str(&Self::format_doc_comment(&class.doc));

        // Show field count and method count
        result.push_str(&format!("\n\n- {} field(s)", class.fields.len()));
        result.push_str(&format!("\n- {} method(s)", class.methods.len()));

        result
    }

    fn format_method(class_name: &str, method: &Function) -> String {
        let mut result = String::new();
        result.push_str("```plat\n");

        if method.is_public {
            result.push_str("pub ");
        }
        if method.is_virtual {
            result.push_str("virtual ");
        }
        if method.is_override {
            result.push_str("override ");
        }

        result.push_str("fn ");
        result.push_str(&method.name);
        result.push('(');

        // Parameters (skip 'self' if it's the first param)
        let params_to_show: Vec<_> = method.params.iter()
            .filter(|p| p.name != "self")
            .collect();

        for (i, param) in params_to_show.iter().enumerate() {
            if i > 0 {
                result.push_str(", ");
            }
            result.push_str(&param.name);
            result.push_str(": ");
            result.push_str(&Self::format_type(&param.ty));
        }

        result.push(')');

        // Return type
        if let Some(ret_ty) = &method.return_type {
            result.push_str(" -> ");
            result.push_str(&Self::format_type(ret_ty));
        }

        result.push_str("\n```\n");
        result.push_str(&format!("\n**Method**: `{}::{}`", class_name, method.name));

        // Add doc comment if present
        result.push_str(&Self::format_doc_comment(&method.doc));

        result
    }

    fn format_enum(enum_decl: &EnumDecl) -> String {
        let mut result = String::new();
        result.push_str("```plat\n");

        if enum_decl.is_public {
            result.push_str("pub ");
        }

        result.push_str("enum ");
        result.push_str(&enum_decl.name);
        result.push_str("\n```\n");
        result.push_str(&format!("\n**Enum**: `{}`", enum_decl.name));

        // Add doc comment if present
        result.push_str(&Self::format_doc_comment(&enum_decl.doc));

        // Show variants
        result.push_str(&format!("\n\n**Variants** ({}):", enum_decl.variants.len()));
        for variant in &enum_decl.variants {
            result.push_str("\n- `");
            result.push_str(&variant.name);
            if !variant.fields.is_empty() {
                result.push('(');
                for (i, field) in variant.fields.iter().enumerate() {
                    if i > 0 {
                        result.push_str(", ");
                    }
                    result.push_str(&Self::format_type(field));
                }
                result.push(')');
            }
            result.push('`');
        }

        result
    }

    fn format_variant(enum_name: &str, variant: &EnumVariant) -> String {
        let mut result = String::new();
        result.push_str("```plat\n");
        result.push_str(enum_name);
        result.push_str("::");
        result.push_str(&variant.name);

        if !variant.fields.is_empty() {
            result.push('(');
            for (i, field) in variant.fields.iter().enumerate() {
                if i > 0 {
                    result.push_str(", ");
                }
                result.push_str(&Self::format_type(field));
            }
            result.push(')');
        }

        result.push_str("\n```\n");
        result.push_str(&format!("\n**Enum Variant**: `{}::{}`", enum_name, variant.name));

        // Add doc comment if present
        result.push_str(&Self::format_doc_comment(&variant.doc));

        result
    }

    fn format_test_function(func: &Function) -> String {
        let mut result = Self::format_function(func);
        result.push_str("\n\n*Test function*");
        result
    }

    fn format_bench_function(func: &Function) -> String {
        let mut result = Self::format_function(func);
        result.push_str("\n\n*Benchmark function*");
        result
    }

    fn format_type(ty: &Type) -> String {
        match ty {
            Type::Int8(_) => "Int8".to_string(),
            Type::Int16(_) => "Int16".to_string(),
            Type::Int32(_) => "Int32".to_string(),
            Type::Int64(_) => "Int64".to_string(),
            Type::Float8(_) => "Float8".to_string(),
            Type::Float16(_) => "Float16".to_string(),
            Type::Float32(_) => "Float32".to_string(),
            Type::Float64(_) => "Float64".to_string(),
            Type::Bool(_) => "Bool".to_string(),
            Type::String(_) => "String".to_string(),
            Type::List(elem_ty, _) => {
                format!("List<{}>", Self::format_type(elem_ty))
            }
            Type::Dict(key_ty, val_ty, _) => {
                format!("Dict<{}, {}>", Self::format_type(key_ty), Self::format_type(val_ty))
            }
            Type::Set(elem_ty, _) => {
                format!("Set<{}>", Self::format_type(elem_ty))
            }
            Type::Named(name, type_args, _) => {
                if type_args.is_empty() {
                    name.clone()
                } else {
                    let mut result = name.clone();
                    result.push('<');
                    for (i, arg) in type_args.iter().enumerate() {
                        if i > 0 {
                            result.push_str(", ");
                        }
                        result.push_str(&Self::format_type(arg));
                    }
                    result.push('>');
                    result
                }
            }
        }
    }
}
