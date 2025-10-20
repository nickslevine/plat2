use plat_ast::*;
use tower_lsp::lsp_types::*;

/// Context for function call signature help
#[derive(Debug, Clone)]
pub struct CallContext {
    pub function_name: String,
    pub active_parameter: usize,
}

/// Helper to build signature help from function signatures
pub struct SignatureHelpBuilder;

impl SignatureHelpBuilder {
    /// Find function signature information in the AST
    pub fn find_function_signature(program: &Program, function_name: &str) -> Option<SignatureInformation> {
        // Search for functions
        for func in &program.functions {
            if func.name == function_name {
                return Some(Self::build_signature(func));
            }
        }

        // Search for methods in classes
        for class in &program.classes {
            for method in &class.methods {
                if method.name == function_name {
                    return Some(Self::build_signature(method));
                }
            }
        }

        // Search for enum methods
        for enum_decl in &program.enums {
            for method in &enum_decl.methods {
                if method.name == function_name {
                    return Some(Self::build_signature(method));
                }
            }
        }

        // Search test blocks
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                if func.name == function_name {
                    return Some(Self::build_signature(func));
                }
            }
        }

        // Search bench blocks
        for bench_block in &program.bench_blocks {
            for func in &bench_block.functions {
                if func.name == function_name {
                    return Some(Self::build_signature(func));
                }
            }
        }

        None
    }

    /// Build signature information from a function
    fn build_signature(func: &Function) -> SignatureInformation {
        // Build the signature label
        let mut label = String::new();
        label.push_str(&func.name);
        label.push('(');

        let mut parameters = Vec::new();

        for (i, param) in func.params.iter().enumerate() {
            if i > 0 {
                label.push_str(", ");
            }

            let param_start = label.len();
            label.push_str(&param.name);
            label.push_str(": ");
            label.push_str(&Self::format_type(&param.ty));
            let param_end = label.len();

            parameters.push(ParameterInformation {
                label: ParameterLabel::LabelOffsets([param_start as u32, param_end as u32]),
                documentation: None,
            });
        }

        label.push(')');

        // Add return type
        if let Some(ret_ty) = &func.return_type {
            label.push_str(" -> ");
            label.push_str(&Self::format_type(ret_ty));
        }

        SignatureInformation {
            label,
            documentation: func.doc.as_ref().map(|doc| {
                Documentation::MarkupContent(MarkupContent {
                    kind: MarkupKind::Markdown,
                    value: doc.clone(),
                })
            }),
            parameters: Some(parameters),
            active_parameter: None,
        }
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

/// Find the function call context at cursor position
/// Returns the function name and the active parameter index
pub fn find_call_context(source: &str, offset: usize) -> Option<CallContext> {
    // Walk backwards from the cursor to find the opening parenthesis
    // Count commas to determine which parameter we're on
    let mut paren_depth = 0;
    let mut comma_count = 0;
    let mut func_name_end = None;

    // First, find the opening '(' and count commas
    for (i, ch) in source[..offset].char_indices().rev() {
        match ch {
            ')' => paren_depth += 1,
            '(' => {
                if paren_depth == 0 {
                    // Found the opening paren for our call
                    func_name_end = Some(i);
                    break;
                } else {
                    paren_depth -= 1;
                }
            }
            ',' if paren_depth == 0 => {
                comma_count += 1;
            }
            _ => {}
        }
    }

    let func_name_end = func_name_end?;

    // Now extract the function name before the '('
    // Walk backwards from '(' to find the start of the identifier
    let before_paren = &source[..func_name_end];
    let func_name_start = before_paren
        .char_indices()
        .rev()
        .take_while(|(_, ch)| ch.is_alphanumeric() || *ch == '_')
        .last()
        .map(|(i, _)| i)?;

    let function_name = before_paren[func_name_start..].trim().to_string();

    Some(CallContext {
        function_name,
        active_parameter: comma_count,
    })
}
