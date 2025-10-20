use crate::{FieldInfo, FunctionSignature, HirType};
use std::collections::HashMap;

/// Type substitution for generic type parameters
/// Maps type parameter names (like "T", "U") to concrete types (like HirType::Int32)
pub type TypeSubstitution = HashMap<String, HirType>;

/// Trait for types that can have type parameters substituted
pub trait TypeSubstitutable {
    fn substitute_types(&self, substitution: &TypeSubstitution) -> Self;
}

impl TypeSubstitutable for HirType {
    fn substitute_types(&self, substitution: &TypeSubstitution) -> Self {
        match self {
            HirType::TypeParameter(param_name) => {
                // Replace type parameter with concrete type if available
                substitution.get(param_name).cloned().unwrap_or_else(|| {
                    // If no substitution available, keep as type parameter
                    // This shouldn't happen in well-formed code after monomorphization
                    self.clone()
                })
            }
            HirType::List(element_type) => {
                HirType::List(Box::new(element_type.substitute_types(substitution)))
            }
            HirType::Dict(key_type, value_type) => {
                HirType::Dict(
                    Box::new(key_type.substitute_types(substitution)),
                    Box::new(value_type.substitute_types(substitution))
                )
            }
            HirType::Set(element_type) => {
                HirType::Set(Box::new(element_type.substitute_types(substitution)))
            }
            HirType::Enum(name, type_params) => {
                HirType::Enum(
                    name.clone(),
                    type_params.iter().map(|t| t.substitute_types(substitution)).collect()
                )
            }
            HirType::Class(name, type_params) => {
                HirType::Class(
                    name.clone(),
                    type_params.iter().map(|t| t.substitute_types(substitution)).collect()
                )
            }
            HirType::Task(inner_type) => {
                HirType::Task(Box::new(inner_type.substitute_types(substitution)))
            }
            HirType::Channel(inner_type) => {
                HirType::Channel(Box::new(inner_type.substitute_types(substitution)))
            }
            // Primitive types and newtypes don't need substitution
            HirType::Bool | HirType::Int8 | HirType::Int16 | HirType::Int32 | HirType::Int64 | HirType::Float8 | HirType::Float16 | HirType::Float32 | HirType::Float64 | HirType::String | HirType::Unit | HirType::Never | HirType::Newtype(_) => {
                self.clone()
            }
        }
    }
}

impl TypeSubstitutable for FieldInfo {
    fn substitute_types(&self, substitution: &TypeSubstitution) -> Self {
        FieldInfo {
            ty: self.ty.substitute_types(substitution),
            is_mutable: self.is_mutable,
            is_public: self.is_public,
            doc: self.doc.clone(), // Preserve documentation
        }
    }
}

impl TypeSubstitutable for FunctionSignature {
    fn substitute_types(&self, substitution: &TypeSubstitution) -> Self {
        FunctionSignature {
            type_params: self.type_params.clone(), // Type params don't need substitution
            params: self.params.iter().map(|(name, ty)| (name.clone(), ty.substitute_types(substitution))).collect(),
            default_values: self.default_values.clone(), // Default values are expressions, not types
            return_type: self.return_type.substitute_types(substitution),
            is_mutable: self.is_mutable,
            is_public: self.is_public,
            doc: self.doc.clone(), // Preserve documentation
        }
    }
}
