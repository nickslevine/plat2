/// Type conversion utilities for the Plat code generator
/// Handles conversions between AstType, HirType, VariableType, and Cranelift types

use plat_ast::{self as ast, Type as AstType};
use plat_hir::HirType;
use plat_diags::Span;
use cranelift_codegen::ir::types::*;
use std::collections::HashMap;

use crate::VariableType;

/// Convert a VariableType to a Cranelift IR type
pub fn variable_type_to_cranelift_type(var_type: &VariableType) -> Type {
    match var_type {
        VariableType::Bool => I32,      // Booleans are represented as i32
        VariableType::Int8 => I8,
        VariableType::Int16 => I16,
        VariableType::Int32 => I32,
        VariableType::Int64 => I64,
        VariableType::Float8 => F32,    // Using F32 for 8-bit float
        VariableType::Float16 => F32,   // Using F32 for 16-bit float
        VariableType::Float32 => F32,
        VariableType::Float64 => F64,
        VariableType::String => I64,    // Strings are pointers
        VariableType::Array(_) => I64,  // Arrays are pointers
        VariableType::Dict => I64,      // Dicts are pointers
        VariableType::Set => I64,       // Sets are pointers
        VariableType::Class(_) => I64,  // Class instances are pointers
        VariableType::Enum(_) => I64,   // Enums are 64-bit values (discriminant + data)
        VariableType::Task(_) => I64,   // Task handles are 64-bit IDs
        VariableType::Channel(_) => I64, // Channel IDs are 64-bit
    }
}

/// Resolve both type aliases and newtypes to their underlying types
pub fn resolve_type_alias_or_newtype(
    type_aliases: &HashMap<String, AstType>,
    newtypes: &HashMap<String, AstType>,
    ty: &AstType
) -> AstType {
    match ty {
        AstType::Named(name, type_params, _) if type_params.is_empty() => {
            // Check if this is a newtype first (resolve to underlying type)
            if let Some(resolved) = newtypes.get(name) {
                // Recursively resolve in case of chained newtypes/aliases
                resolve_type_alias_or_newtype(type_aliases, newtypes, resolved)
            }
            // Check if this is a type alias
            else if let Some(resolved) = type_aliases.get(name) {
                // Recursively resolve in case of chained aliases
                resolve_type_alias_or_newtype(type_aliases, newtypes, resolved)
            } else {
                ty.clone()
            }
        }
        _ => ty.clone(),
    }
}

/// Resolve a type alias recursively (static version)
pub fn resolve_type_alias_static(type_aliases: &HashMap<String, AstType>, ty: &AstType) -> AstType {
    match ty {
        AstType::Named(name, type_params, _) if type_params.is_empty() => {
            // Check if this is a type alias
            if let Some(resolved) = type_aliases.get(name) {
                // Recursively resolve in case of chained aliases
                resolve_type_alias_static(type_aliases, resolved)
            } else {
                ty.clone()
            }
        }
        _ => ty.clone(),
    }
}

/// Convert an AST type to a Cranelift type (resolving aliases first)
pub fn ast_type_to_cranelift(
    ty: &AstType,
    type_aliases: &HashMap<String, AstType>,
    newtypes: &HashMap<String, AstType>
) -> Type {
    let resolved_ty = resolve_type_alias_or_newtype(type_aliases, newtypes, ty);
    match resolved_ty {
        AstType::String(_) => I64,
        AstType::Int64(_) => I64,
        AstType::Float64(_) => F64,
        AstType::List(_, _) => I64,
        AstType::Dict(_, _, _) => I64,
        AstType::Set(_, _) => I64,
        AstType::Named(_, _, _) => I64, // Custom types (classes, enums) are pointers
        AstType::Bool(_) => I32, // Booleans are I32
        AstType::Int8(_) => I8,
        AstType::Int16(_) => I16,
        AstType::Int32(_) => I32,
        AstType::Float8(_) => F32, // Cranelift doesn't support 8-bit floats, use F32
        AstType::Float16(_) => F32, // Cranelift doesn't support 16-bit floats, use F32
        AstType::Float32(_) => F32,
    }
}

/// Convert a HIR type to a Cranelift type
pub fn hir_type_to_cranelift(ty: &HirType) -> Type {
    match ty {
        HirType::Bool => I32,
        HirType::Int8 => I8,
        HirType::Int16 => I16,
        HirType::Int32 => I32,
        HirType::Int64 => I64,
        HirType::Float8 => F32, // Cranelift doesn't support 8-bit floats, use F32
        HirType::Float16 => F32, // Cranelift doesn't support 16-bit floats, use F32
        HirType::Float32 => F32,
        HirType::Float64 => F64,
        HirType::String => I64,
        HirType::List(_) => I64,
        HirType::Dict(_, _) => I64,
        HirType::Set(_) => I64,
        HirType::Enum(_, _) => I64, // Enums are pointers
        HirType::Class(_, _) => I64, // Classes are pointers
        HirType::TypeParameter(_) => I64, // Generic type parameters become pointers at runtime
        HirType::Newtype(_) => I64, // Newtypes are represented the same as their underlying type (usually pointer)
        HirType::Task(_) => I64, // Task handles are pointers
        HirType::Channel(_) => I64, // Channels are pointers
        HirType::Unit => I64, // Unit type is represented as i64 0
        HirType::Never => I64, // Never type (functions that don't return) - value is never used
    }
}

/// Convert an AST type to a VariableType (static version for use in helper methods)
pub fn ast_type_to_variable_type_static(type_aliases: &HashMap<String, AstType>, ast_type: &AstType) -> VariableType {
    let resolved_ty = resolve_type_alias_static(type_aliases, ast_type);
    match resolved_ty {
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
        AstType::List(element_type, _) => {
            let element_var_type = ast_type_to_variable_type_static(type_aliases, &element_type);
            VariableType::Array(Box::new(element_var_type))
        }
        AstType::Dict(_, _, _) => VariableType::Dict,
        AstType::Set(_, _) => VariableType::Set,
        AstType::Named(type_name, type_params, _) => {
            // Check if this is a Task<T> type
            if type_name == "Task" && type_params.len() == 1 {
                let inner_var_type = ast_type_to_variable_type_static(type_aliases, &type_params[0]);
                VariableType::Task(Box::new(inner_var_type))
            } else {
                VariableType::Class(type_name.clone())
            }
        }
    }
}

/// Convert HIR type to VariableType
pub fn hir_type_to_variable_type(hir_type: &plat_hir::HirType) -> VariableType {
    use plat_hir::HirType;
    match hir_type {
        HirType::Bool => VariableType::Bool,
        HirType::Int8 => VariableType::Int8,
        HirType::Int16 => VariableType::Int16,
        HirType::Int32 => VariableType::Int32,
        HirType::Int64 => VariableType::Int64,
        HirType::Float8 => VariableType::Float8,
        HirType::Float16 => VariableType::Float16,
        HirType::Float32 => VariableType::Float32,
        HirType::Float64 => VariableType::Float64,
        HirType::String => VariableType::String,
        HirType::List(elem) => VariableType::Array(Box::new(hir_type_to_variable_type(elem))),
        HirType::Dict(_, _) => VariableType::Dict,
        HirType::Set(_) => VariableType::Set,
        HirType::Class(name, _) => VariableType::Class(name.clone()),
        HirType::Enum(name, _) => VariableType::Enum(name.clone()),
        HirType::Task(inner) => VariableType::Task(Box::new(hir_type_to_variable_type(inner))),
        HirType::Channel(inner) => VariableType::Channel(Box::new(hir_type_to_variable_type(inner))),
        _ => VariableType::Int32, // Default fallback
    }
}

/// Convert AstType to HirType
pub fn ast_type_to_hir_type(ast_ty: &AstType) -> HirType {
    match ast_ty {
        AstType::Bool(_) => HirType::Bool,
        AstType::Int8(_) => HirType::Int8,
        AstType::Int16(_) => HirType::Int16,
        AstType::Int32(_) => HirType::Int32,
        AstType::Int64(_) => HirType::Int64,
        AstType::Float8(_) => HirType::Float8,
        AstType::Float16(_) => HirType::Float16,
        AstType::Float32(_) => HirType::Float32,
        AstType::Float64(_) => HirType::Float64,
        AstType::String(_) => HirType::String,
        AstType::List(inner, _) => HirType::List(Box::new(ast_type_to_hir_type(inner))),
        AstType::Dict(k, v, _) => HirType::Dict(
            Box::new(ast_type_to_hir_type(k)),
            Box::new(ast_type_to_hir_type(v))
        ),
        AstType::Set(inner, _) => HirType::Set(Box::new(ast_type_to_hir_type(inner))),
        AstType::Named(name, args, _) => {
            let hir_args = args.iter().map(|arg| ast_type_to_hir_type(arg)).collect();
            HirType::Class(name.clone(), hir_args)
        }
    }
}

/// Convert HIR Type to AST Type
pub fn hir_type_to_ast_type(hir_ty: &HirType) -> AstType {
    match hir_ty {
        HirType::Bool => AstType::Bool(Span::new(0, 0)),
        HirType::Int8 => AstType::Int8(Span::new(0, 0)),
        HirType::Int16 => AstType::Int16(Span::new(0, 0)),
        HirType::Int32 => AstType::Int32(Span::new(0, 0)),
        HirType::Int64 => AstType::Int64(Span::new(0, 0)),
        HirType::Float8 => AstType::Float8(Span::new(0, 0)),
        HirType::Float16 => AstType::Float16(Span::new(0, 0)),
        HirType::Float32 => AstType::Float32(Span::new(0, 0)),
        HirType::Float64 => AstType::Float64(Span::new(0, 0)),
        HirType::String => AstType::String(Span::new(0, 0)),
        HirType::List(inner) => AstType::List(Box::new(hir_type_to_ast_type(inner)), Span::new(0, 0)),
        HirType::Dict(k, v) => AstType::Dict(
            Box::new(hir_type_to_ast_type(k)),
            Box::new(hir_type_to_ast_type(v)),
            Span::new(0, 0)
        ),
        HirType::Set(inner) => AstType::Set(Box::new(hir_type_to_ast_type(inner)), Span::new(0, 0)),
        HirType::Enum(name, type_args) => {
            let args = type_args.iter().map(|arg| hir_type_to_ast_type(arg)).collect();
            AstType::Named(name.clone(), args, Span::new(0, 0))
        }
        HirType::Class(name, type_args) => {
            let args = type_args.iter().map(|arg| hir_type_to_ast_type(arg)).collect();
            AstType::Named(name.clone(), args, Span::new(0, 0))
        }
        HirType::TypeParameter(name) => AstType::Named(name.clone(), vec![], Span::new(0, 0)),
        HirType::Newtype(name) => AstType::Named(name.clone(), vec![], Span::new(0, 0)),
        HirType::Task(inner) => {
            let args = vec![hir_type_to_ast_type(inner)];
            AstType::Named("Task".to_string(), args, Span::new(0, 0))
        }
        HirType::Channel(inner) => {
            let args = vec![hir_type_to_ast_type(inner)];
            AstType::Named("Channel".to_string(), args, Span::new(0, 0))
        }
        HirType::Unit => AstType::Named("Unit".to_string(), vec![], Span::new(0, 0)),
        HirType::Never => AstType::Named("Never".to_string(), vec![], Span::new(0, 0)),
    }
}

/// Convert AST Type to HIR Type (simplified version without full context)
pub fn ast_type_to_hir_type_simple(ast_ty: &AstType) -> HirType {
    match ast_ty {
        AstType::Bool(_) => HirType::Bool,
        AstType::Int8(_) => HirType::Int8,
        AstType::Int16(_) => HirType::Int16,
        AstType::Int32(_) => HirType::Int32,
        AstType::Int64(_) => HirType::Int64,
        AstType::Float8(_) => HirType::Float8,
        AstType::Float16(_) => HirType::Float16,
        AstType::Float32(_) => HirType::Float32,
        AstType::Float64(_) => HirType::Float64,
        AstType::String(_) => HirType::String,
        AstType::List(inner, _) => HirType::List(Box::new(ast_type_to_hir_type_simple(inner))),
        AstType::Dict(k, v, _) => HirType::Dict(
            Box::new(ast_type_to_hir_type_simple(k)),
            Box::new(ast_type_to_hir_type_simple(v))
        ),
        AstType::Set(inner, _) => HirType::Set(Box::new(ast_type_to_hir_type_simple(inner))),
        AstType::Named(name, type_args, _) => {
            // For named types, we need to determine if it's a class or enum
            // For now, default to class with type arguments
            let args: Vec<HirType> = type_args.iter().map(|arg| ast_type_to_hir_type_simple(arg)).collect();
            // Common enums
            if name == "Option" || name == "Result" {
                HirType::Enum(name.clone(), args)
            } else if name == "Task" {
                if !args.is_empty() {
                    HirType::Task(Box::new(args[0].clone()))
                } else {
                    HirType::Class(name.clone(), args)
                }
            } else if name == "Channel" {
                if !args.is_empty() {
                    HirType::Channel(Box::new(args[0].clone()))
                } else {
                    HirType::Class(name.clone(), args)
                }
            } else {
                HirType::Class(name.clone(), args)
            }
        }
    }
}

/// Helper to convert AstType to VariableType (simplified version without type alias resolution)
pub fn ast_to_var_type_simple(ty: &AstType) -> VariableType {
    match ty {
        AstType::Bool(_) => VariableType::Bool,
        AstType::Int32(_) => VariableType::Int32,
        AstType::Int64(_) => VariableType::Int64,
        AstType::String(_) => VariableType::String,
        _ => VariableType::Int32,
    }
}
