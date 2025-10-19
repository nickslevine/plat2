/// Type inference utilities for the Plat code generator
/// Infers types from expressions, blocks, and match arms

use plat_ast::{self as ast, Block, Expression, IntType, FloatType, Literal, MatchArm, Pattern, Statement, BinaryOp};
use plat_ast::Type as AstType;
use std::collections::HashMap;

use crate::{VariableType, ClassMetadata};

/// Determine the variable type that a match expression returns
pub fn determine_match_return_type(arms: &[MatchArm], _variable_types: &HashMap<String, VariableType>) -> VariableType {
    if arms.is_empty() {
        return VariableType::Int32;
    }

    // Check if the arm body is an identifier that refers to a pattern binding
    // If so, use the type from the pattern binding
    for arm in arms {
        if let Expression::Identifier { name, .. } = &arm.body {
            // Check if this identifier is a pattern binding
            if let Pattern::EnumVariant { bindings, .. } = &arm.pattern {
                for (binding_name, binding_type) in bindings {
                    if binding_name == name {
                        // Found the binding, convert its type
                        return match binding_type {
                            AstType::Bool(_) => VariableType::Bool,
                            AstType::Int8(_) => VariableType::Int8,
                            AstType::Int16(_) => VariableType::Int16,
                            AstType::Int32(_) => VariableType::Int32,
                            AstType::Int64(_) => VariableType::Int64,
                            AstType::Float8(_) => VariableType::Float8,
                            AstType::Float16(_) => VariableType::Float16,
                            AstType::Float32(_) => VariableType::Float32,
                            AstType::Float64(_) => VariableType::Float64,
                            AstType::String(_) => VariableType::String,
                            AstType::List(elem, _) => VariableType::Array(Box::new(VariableType::Int32)), // Simplified
                            AstType::Dict(_, _, _) => VariableType::Dict,
                            AstType::Set(_, _) => VariableType::Set,
                            AstType::Named(type_name, _, _) => VariableType::Class(type_name.clone()),
                        };
                    }
                }
            }
        }
    }

    // Check all arms to determine if we have mixed types requiring unified handling
    let mut has_string_literal = false;
    let mut has_integer_literal = false;

    for arm in arms {
        match &arm.body {
            Expression::Literal(Literal::String(_, _)) => has_string_literal = true,
            Expression::Literal(Literal::InterpolatedString(_, _)) => has_string_literal = true,
            Expression::Literal(Literal::Integer(_, _, _)) => has_integer_literal = true,
            _ => {}
        }
    }

    // If we have string literals, use String (I64)
    if has_string_literal {
        return VariableType::String;
    }

    // For integer literals, use I32
    if has_integer_literal {
        return VariableType::Int32;
    }

    // Fallback to specific type detection
    match &arms[0].body {
        Expression::Literal(Literal::Bool(_, _)) => VariableType::Bool,
        Expression::Literal(Literal::Array(_, _)) => VariableType::Array(Box::new(VariableType::Int32)),
        Expression::Literal(Literal::Dict(_, _)) => VariableType::Dict,
        Expression::Literal(Literal::Set(_, _)) => VariableType::Set,
        Expression::EnumConstructor { enum_name, .. } => VariableType::Enum(enum_name.clone()),
        Expression::ConstructorCall { class_name, .. } => VariableType::Class(class_name.clone()),
        _ => VariableType::Int32,
    }
}

/// Infer the element type from an iterable expression (array)
/// This looks at the expression structure to determine what type of elements it contains
pub fn infer_element_type(iterable: &Expression, variable_types: &HashMap<String, VariableType>, class_metadata: &HashMap<String, ClassMetadata>) -> VariableType {
    match iterable {
        // Direct array literal: look at first element to infer type
        Expression::Literal(Literal::Array(elements, _)) => {
            if elements.is_empty() {
                return VariableType::Int32; // Default for empty arrays
            }
            match &elements[0] {
                Expression::Literal(Literal::Bool(_, _)) => VariableType::Bool,
                Expression::Literal(Literal::Integer(_, _, _)) => VariableType::Int32,
                Expression::Literal(Literal::String(_, _)) => VariableType::String,
                Expression::Literal(Literal::InterpolatedString(_, _)) => VariableType::String,
                Expression::EnumConstructor { enum_name, .. } => VariableType::Enum(enum_name.clone()),
                Expression::ConstructorCall { class_name, .. } => VariableType::Class(class_name.clone()),
                Expression::Literal(Literal::Array(_, _)) => VariableType::Array(Box::new(VariableType::Int32)),
                Expression::Literal(Literal::Dict(_, _)) => VariableType::Dict,
                Expression::Literal(Literal::Set(_, _)) => VariableType::Set,
                Expression::Identifier { name, .. } => {
                    // Look up the variable's type
                    variable_types.get(name).cloned().unwrap_or(VariableType::Int32)
                }
                _ => VariableType::Int32,
            }
        }
        // Variable reference: look up its type in variable_types
        Expression::Identifier { name, .. } => {
            // For arrays stored in variables, extract the element type from Array(element_type)
            match variable_types.get(name) {
                Some(VariableType::Array(element_type)) => *element_type.clone(),
                _ => VariableType::Int32, // Default if not found or not an array
            }
        }
        // Member access: look up field type from class metadata (added for class fields like self.items)
        Expression::MemberAccess { object, member, .. } => {
            // Check if this is self.field_name (Expression::Self_)
            let is_self_access = matches!(object.as_ref(), Expression::Self_ { .. }) ||
                (matches!(object.as_ref(), Expression::Identifier { name, .. } if name == "self"));

            if is_self_access {
                // Look up self's class type
                if let Some(VariableType::Class(class_name)) = variable_types.get("self") {
                    // Look up the class metadata
                    if let Some(metadata) = class_metadata.get(class_name) {
                        // Find the field in class metadata
                        if let Some(field) = metadata.fields.iter().find(|f| f.name == *member) {
                            // Check if field is a List type and extract element type
                            if let AstType::List(element_ast_type, _) = &field.ty {
                                // Convert element type to VariableType
                                match element_ast_type.as_ref() {
                                    AstType::Int32(_) => return VariableType::Int32,
                                    AstType::Int64(_) => return VariableType::Int64,
                                    AstType::Float32(_) => return VariableType::Float32,
                                    AstType::Float64(_) => return VariableType::Float64,
                                    AstType::String(_) => return VariableType::String,
                                    AstType::Bool(_) => return VariableType::Bool,
                                    AstType::Named(class_name, _, _) => return VariableType::Class(class_name.clone()),
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }
            // Fallback to default
            VariableType::Int32
        }
        // Method call that returns an array
        Expression::MethodCall { .. } => {
            VariableType::Int32 // Default assumption
        }
        // Function call that returns an array
        Expression::Call { .. } => {
            VariableType::Int32 // Default assumption
        }
        _ => VariableType::Int32,
    }
}

/// Infer the type of an expression based on its structure
pub fn infer_expression_type(expr: &Expression, variable_types: &HashMap<String, VariableType>) -> VariableType {
    match expr {
        Expression::Literal(Literal::Bool(_, _)) => VariableType::Bool,
        Expression::Literal(Literal::Integer(_, int_type, _)) => {
            match int_type {
                IntType::I8 => VariableType::Int8,
                IntType::I16 => VariableType::Int16,
                IntType::I32 => VariableType::Int32,
                IntType::I64 => VariableType::Int64,
            }
        }
        Expression::Literal(Literal::Float(_, float_type, _)) => {
            match float_type {
                FloatType::F8 => VariableType::Float8,
                FloatType::F16 => VariableType::Float16,
                FloatType::F32 => VariableType::Float32,
                FloatType::F64 => VariableType::Float64,
            }
        }
        Expression::Literal(Literal::String(_, _)) => VariableType::String,
        Expression::Literal(Literal::InterpolatedString(_, _)) => VariableType::String,
        Expression::Identifier { name, .. } => {
            variable_types.get(name).cloned().unwrap_or(VariableType::Int32)
        }
        Expression::Binary { left, op, op_span: _, right, .. } => {
            // For arithmetic operations, infer from operands
            match op {
                BinaryOp::Add | BinaryOp::Subtract | BinaryOp::Multiply | BinaryOp::Divide | BinaryOp::Modulo => {
                    let left_type = infer_expression_type(left, variable_types);
                    let right_type = infer_expression_type(right, variable_types);
                    // Priority: F64 > F32/F16/F8 > I64 > I32/I16/I8
                    if left_type == VariableType::Float64 || right_type == VariableType::Float64 {
                        VariableType::Float64
                    } else if matches!(left_type, VariableType::Float32 | VariableType::Float16 | VariableType::Float8)
                           || matches!(right_type, VariableType::Float32 | VariableType::Float16 | VariableType::Float8) {
                        left_type.clone()
                    } else if left_type == VariableType::Int64 || right_type == VariableType::Int64 {
                        VariableType::Int64
                    } else {
                        left_type.clone()
                    }
                }
                _ => VariableType::Bool, // Comparison and logical operations return bool
            }
        }
        Expression::MethodCall { object, method, .. } => {
            // For Class.init(...), infer the class type
            if let Expression::Identifier { name, .. } = object.as_ref() {
                if method == "init" && name.chars().next().map_or(false, |c| c.is_uppercase()) {
                    return VariableType::Class(name.clone());
                }
            }
            // For other method calls, we can't infer without type info, default to Int32
            VariableType::Int32
        }
        Expression::ConstructorCall { class_name, .. } => {
            // Constructor calls like Point.init(...) return the class type
            VariableType::Class(class_name.clone())
        }
        _ => VariableType::Int32, // Default
    }
}

/// Helper to convert AstType to VariableType (simplified version)
fn ast_to_var_type_simple(ty: &AstType) -> VariableType {
    match ty {
        AstType::Bool(_) => VariableType::Bool,
        AstType::Int8(_) => VariableType::Int8,
        AstType::Int16(_) => VariableType::Int16,
        AstType::Int32(_) => VariableType::Int32,
        AstType::Int64(_) => VariableType::Int64,
        AstType::Float8(_) => VariableType::Float8,
        AstType::Float16(_) => VariableType::Float16,
        AstType::Float32(_) => VariableType::Float32,
        AstType::Float64(_) => VariableType::Float64,
        AstType::String(_) => VariableType::String,
        AstType::List(elem, _) => VariableType::Array(Box::new(ast_to_var_type_simple(elem))),
        AstType::Dict(_, _, _) => VariableType::Dict,
        AstType::Set(_, _) => VariableType::Set,
        AstType::Named(name, _, _) => {
            if name.starts_with(char::is_uppercase) {
                VariableType::Class(name.clone())
            } else {
                VariableType::Int32
            }
        }
    }
}

/// Infer the return type of a block by analyzing return statements
/// Builds up local variable types as it processes statements
pub fn infer_block_return_type(block: &Block, outer_variable_types: &HashMap<String, VariableType>) -> VariableType {
    let mut local_types = outer_variable_types.clone();

    for stmt in &block.statements {
        match stmt {
            Statement::Let { name, ty, .. } | Statement::Var { name, ty, .. } => {
                // Track locally declared variables
                let var_type = ast_to_var_type_simple(ty);
                local_types.insert(name.clone(), var_type);
            }
            Statement::Return { value, .. } => {
                if let Some(expr) = value {
                    return infer_expression_type(expr, &local_types);
                }
            }
            _ => {}
        }
    }
    // Default to Int32 if no return found
    VariableType::Int32
}

/// Infer the return type of a spawn block (can access symbol table)
pub fn infer_spawn_block_return_type(
    block: &Block,
    outer_variable_types: &HashMap<String, VariableType>,
    symbol_table: Option<&plat_hir::ModuleSymbolTable>
) -> VariableType {
    let mut local_types = outer_variable_types.clone();

    for stmt in &block.statements {
        match stmt {
            Statement::Let { name, ty, .. } | Statement::Var { name, ty, .. } => {
                let var_type = ast_to_var_type_simple(ty);
                local_types.insert(name.clone(), var_type);
            }
            Statement::Return { value, .. } => {
                if let Some(expr) = value {
                    return infer_spawn_expression_type(expr, &local_types, symbol_table);
                }
            }
            _ => {}
        }
    }
    VariableType::Int32
}

/// Infer expression type for spawn blocks (can look up function return types from HIR)
pub fn infer_spawn_expression_type(
    expr: &Expression,
    variable_types: &HashMap<String, VariableType>,
    symbol_table: Option<&plat_hir::ModuleSymbolTable>
) -> VariableType {
    match expr {
        Expression::Call { function, .. } => {
            // Look up the function return type from symbol table
            if let Some(st) = symbol_table {
                if let Some(symbol) = st.global_symbols.get(function) {
                    if let plat_hir::Symbol::Function(func_sig) = symbol {
                        return crate::type_conversions::hir_type_to_variable_type(&func_sig.return_type);
                    }
                }
            }
            // Default to Int32 if symbol table not available or function not found
            VariableType::Int32
        }
        _ => {
            // For other expressions, use the existing function
            infer_expression_type(expr, variable_types)
        }
    }
}

/// Get the spawn function name for a given return type
pub fn get_spawn_function_name(return_type: &VariableType) -> &'static str {
    match return_type {
        VariableType::Bool => "plat_spawn_task_bool",
        VariableType::Int32 => "plat_spawn_task_i32",
        VariableType::Int64 => "plat_spawn_task_i64",
        VariableType::Float32 => "plat_spawn_task_f32",
        VariableType::Float64 => "plat_spawn_task_f64",
        VariableType::String => "plat_spawn_task_string",
        VariableType::Array(_) => "plat_spawn_task_ptr",
        VariableType::Dict => "plat_spawn_task_ptr",
        VariableType::Set => "plat_spawn_task_ptr",
        VariableType::Class(_) => "plat_spawn_task_ptr",
        VariableType::Enum(_) => "plat_spawn_task_ptr",
        _ => "plat_spawn_task_i64", // Default fallback
    }
}

/// Get the await function name for a given return type
pub fn get_await_function_name(return_type: &VariableType) -> &'static str {
    match return_type {
        VariableType::Bool => "plat_await_task_bool",
        VariableType::Int32 => "plat_await_task_i32",
        VariableType::Int64 => "plat_await_task_i64",
        VariableType::Float32 => "plat_await_task_f32",
        VariableType::Float64 => "plat_await_task_f64",
        VariableType::String => "plat_await_task_string",
        VariableType::Array(_) => "plat_await_task_ptr",
        VariableType::Dict => "plat_await_task_ptr",
        VariableType::Set => "plat_await_task_ptr",
        VariableType::Class(_) => "plat_await_task_ptr",
        VariableType::Enum(_) => "plat_await_task_ptr",
        _ => "plat_await_task_i64", // Default fallback
    }
}
