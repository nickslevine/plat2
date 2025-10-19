/// Class metadata management for OOP support
/// Handles class fields, vtables, and inheritance

use plat_ast::{self as ast, Type as AstType};
use plat_hir::HirType;
use cranelift_codegen::ir::types::*;
use cranelift_module::FuncId;
use std::collections::HashMap;

/// Metadata about a class field
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct ClassField {
    pub name: String,
    pub ty: AstType,
    pub offset: i32,
    pub cranelift_type: Type,
}

/// Metadata about a virtual method in a class
#[derive(Debug, Clone)]
pub struct VirtualMethod {
    pub name: String,
    pub vtable_index: usize,
    pub func_id: Option<FuncId>,
}

/// Metadata about a class definition
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct ClassMetadata {
    pub name: String,
    pub fields: Vec<ClassField>,
    pub size: i32,
    pub parent_class: Option<String>,
    pub virtual_methods: Vec<VirtualMethod>,
    pub has_vtable: bool,
}

/// Find the actual class that implements a method by walking up the inheritance hierarchy
/// Returns the class name where the method is actually defined
pub fn find_method_implementation(
    class_name: &str,
    method_name: &str,
    functions: &HashMap<String, FuncId>,
    class_metadata: &HashMap<String, ClassMetadata>
) -> Option<String> {
    // First check if the method exists on the current class
    let func_name = format!("{}__{}", class_name, method_name);
    if functions.contains_key(&func_name) {
        return Some(class_name.to_string());
    }

    // If not found, check parent class recursively
    if let Some(metadata) = class_metadata.get(class_name) {
        if let Some(parent_name) = &metadata.parent_class {
            return find_method_implementation(parent_name, method_name, functions, class_metadata);
        }
    }

    None
}

/// Check if a class inherits from another class (including itself)
pub fn class_inherits_from(class_name: &str, base_class: &str, class_metadata: &HashMap<String, ClassMetadata>) -> bool {
    if class_name == base_class {
        return true;
    }

    let mut current = Some(class_name.to_string());
    while let Some(name) = current {
        if name == base_class {
            return true;
        }
        current = class_metadata.get(&name)
            .and_then(|metadata| metadata.parent_class.clone());
    }

    false
}

/// Resolve a class name to its canonical form by trying multiple lookups
/// Handles qualified names like "collections::Int64Stack" -> "std::collections::Int64Stack"
pub fn resolve_class_name<'a>(class_metadata: &'a HashMap<String, ClassMetadata>, class_name: &str) -> Option<&'a String> {
    // Try exact match first
    if class_metadata.contains_key(class_name) {
        return Some(class_name).map(|s| class_metadata.get_key_value(s).unwrap().0);
    }

    // If it contains "::", extract the last component and look for matches
    if class_name.contains("::") {
        let last_component = class_name.split("::").last().unwrap_or(class_name);

        // Look for any key that matches the last component or ends with the full qualified name
        for key in class_metadata.keys() {
            // First, check if the key ends with the full qualified name
            if key.ends_with(class_name) {
                return Some(key);
            }
            // Second, check if the key exactly matches the last component
            if key == last_component {
                return Some(key);
            }
            // Third, check if the key ends with "::ClassName"
            if key.ends_with(&format!("::{}", last_component)) {
                return Some(key);
            }
        }
    }

    None
}

/// Determine if a class needs a finalizer for automatic resource cleanup
///
/// # Arguments
/// * `class_name` - The fully resolved class name
///
/// # Returns
/// `true` if this class wraps external resources and needs automatic cleanup
pub fn needs_finalizer(class_name: &str) -> bool {
    // Check if the class name (ignoring module prefix) matches a resource class
    let base_name = class_name.split("::").last().unwrap_or(class_name);
    matches!(base_name, "Regex")
    // Future: Add "File", "Socket", "Database", etc.
}

/// Get the finalizer function name for a class
///
/// # Arguments
/// * `class_name` - The fully resolved class name
///
/// # Returns
/// The name of the finalizer function in the runtime
pub fn get_finalizer_name(class_name: &str) -> String {
    let base_name = class_name.split("::").last().unwrap_or(class_name);
    format!("plat_finalize_{}", base_name.to_lowercase())
}

/// Get field information (offset and Cranelift type) from class metadata
pub fn get_field_info(
    class_metadata: &HashMap<String, ClassMetadata>,
    class_name: &str,
    field_name: &str
) -> Result<(i32, Type), String> {
    let metadata = class_metadata.get(class_name)
        .ok_or_else(|| format!("Unknown class '{}'", class_name))?;

    let field = metadata.fields.iter()
        .find(|f| f.name == field_name)
        .ok_or_else(|| format!("Unknown field '{}' in class '{}'", field_name, class_name))?;

    Ok((field.offset, field.cranelift_type))
}

/// Get the total size of a class
pub fn get_class_size(class_metadata: &HashMap<String, ClassMetadata>, class_name: &str) -> Result<i32, String> {
    let metadata = class_metadata.get(class_name)
        .ok_or_else(|| format!("Unknown class '{}'", class_name))?;

    Ok(metadata.size)
}

/// Calculate the Cranelift type, size, and alignment for an AST type
pub fn ast_type_to_cranelift_size_align(ast_type: &AstType) -> (Type, i32, i32) {
    match ast_type {
        AstType::String(_) => (I64, 8, 8),
        AstType::Int64(_) => (I64, 8, 8),
        AstType::Float64(_) => (F64, 8, 8),
        AstType::List(_, _) => (I64, 8, 8),
        AstType::Dict(_, _, _) => (I64, 8, 8),
        AstType::Set(_, _) => (I64, 8, 8),
        AstType::Named(_, _, _) => (I64, 8, 8), // Custom types are pointers
        AstType::Int8(_) => (I8, 1, 1),
        AstType::Int16(_) => (I16, 2, 2),
        AstType::Int32(_) => (I32, 4, 4),
        AstType::Float8(_) => (F32, 4, 4),
        AstType::Float16(_) => (F32, 4, 4),
        AstType::Float32(_) => (F32, 4, 4),
        AstType::Bool(_) => (I32, 4, 4),
    }
}
