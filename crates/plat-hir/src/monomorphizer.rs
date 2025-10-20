use crate::{
    ClassInfo, EnumInfo, FieldInfo, FunctionSignature, HirType, TypeSubstitutable, TypeSubstitution,
};
use plat_diags::DiagnosticError;
use std::collections::HashMap;

/// Monomorphization: Generate specialized versions of generic types
pub struct Monomorphizer {
    /// Track which generic types have been instantiated with what concrete types
    /// Key: (generic_type_name, concrete_type_args), Value: specialized_name
    instantiations: HashMap<(String, Vec<HirType>), String>,

    /// Generated specialized types
    pub specialized_classes: HashMap<String, ClassInfo>,
    pub specialized_enums: HashMap<String, EnumInfo>,
    pub specialized_functions: HashMap<String, FunctionSignature>,

    /// Counter for generating unique specialized names
    specialization_counter: usize,
}

impl Monomorphizer {
    pub fn new() -> Self {
        Self {
            instantiations: HashMap::new(),
            specialized_classes: HashMap::new(),
            specialized_enums: HashMap::new(),
            specialized_functions: HashMap::new(),
            specialization_counter: 0,
        }
    }

    /// Convert a HirType to a mangled string for use in specialized names
    fn mangle_type(ty: &HirType) -> String {
        match ty {
            HirType::Bool => "Bool".to_string(),
            HirType::Int8 => "Int8".to_string(),
            HirType::Int16 => "Int16".to_string(),
            HirType::Int32 => "Int32".to_string(),
            HirType::Int64 => "Int64".to_string(),
            HirType::Float8 => "Float8".to_string(),
            HirType::Float16 => "Float16".to_string(),
            HirType::Float32 => "Float32".to_string(),
            HirType::Float64 => "Float64".to_string(),
            HirType::String => "String".to_string(),
            HirType::List(inner) => format!("List_{}", Self::mangle_type(inner)),
            HirType::Dict(k, v) => format!("Dict_{}_{}", Self::mangle_type(k), Self::mangle_type(v)),
            HirType::Set(inner) => format!("Set_{}", Self::mangle_type(inner)),
            HirType::Enum(name, type_args) => {
                if type_args.is_empty() {
                    name.clone()
                } else {
                    let args_str = type_args.iter()
                        .map(|arg| Self::mangle_type(arg))
                        .collect::<Vec<_>>()
                        .join("_");
                    format!("{}_{}", name, args_str)
                }
            }
            HirType::Class(name, type_args) => {
                if type_args.is_empty() {
                    name.clone()
                } else {
                    let args_str = type_args.iter()
                        .map(|arg| Self::mangle_type(arg))
                        .collect::<Vec<_>>()
                        .join("_");
                    format!("{}_{}", name, args_str)
                }
            }
            HirType::TypeParameter(name) => name.clone(),
            HirType::Newtype(name) => name.clone(),
            HirType::Task(inner) => format!("Task_{}", Self::mangle_type(inner)),
            HirType::Channel(inner) => format!("Channel_{}", Self::mangle_type(inner)),
            HirType::Unit => "Unit".to_string(),
            HirType::Never => "Never".to_string(),
        }
    }

    /// Generate a mangled name for a specialized type/function
    fn generate_specialized_name(base_name: &str, type_args: &[HirType]) -> String {
        if type_args.is_empty() {
            return base_name.to_string();
        }

        let args_str = type_args.iter()
            .map(|arg| Self::mangle_type(arg))
            .collect::<Vec<_>>()
            .join("__");

        format!("{}__mono__{}", base_name, args_str)
    }

    /// Get or create a specialized version of a generic class
    pub fn specialize_class(&mut self, class_info: &ClassInfo, type_args: &[HirType]) -> Result<String, DiagnosticError> {
        // If not generic, return original name
        if class_info.type_params.is_empty() {
            return Ok(class_info.name.clone());
        }

        // Check if we already specialized this combination
        let key = (class_info.name.clone(), type_args.to_vec());
        if let Some(specialized_name) = self.instantiations.get(&key) {
            return Ok(specialized_name.clone());
        }

        // Validate type argument count
        if class_info.type_params.len() != type_args.len() {
            return Err(DiagnosticError::Type(
                format!("Class '{}' expects {} type arguments, got {}",
                    class_info.name, class_info.type_params.len(), type_args.len())
            ));
        }

        // Create type substitution map
        let mut substitution = TypeSubstitution::new();
        for (param_name, concrete_type) in class_info.type_params.iter().zip(type_args.iter()) {
            substitution.insert(param_name.clone(), concrete_type.clone());
        }

        // Generate specialized name using predictable mangling
        let specialized_name = Self::generate_specialized_name(&class_info.name, type_args);

        // Create specialized class info
        let specialized_fields: HashMap<String, FieldInfo> = class_info.fields.iter()
            .map(|(name, field)| (name.clone(), field.substitute_types(&substitution)))
            .collect();

        let specialized_methods: HashMap<String, FunctionSignature> = class_info.methods.iter()
            .map(|(name, sig)| (name.clone(), sig.substitute_types(&substitution)))
            .collect();

        let specialized_static_methods: HashMap<String, FunctionSignature> = class_info.static_methods.iter()
            .map(|(name, sig)| (name.clone(), sig.substitute_types(&substitution)))
            .collect();

        // IMPORTANT: Specialize virtual methods too! This is critical for vtable generation
        // when generic classes with virtual methods are specialized (e.g., Iterator<Int32>)
        let specialized_virtual_methods: HashMap<String, FunctionSignature> = class_info.virtual_methods.iter()
            .map(|(name, sig)| (name.clone(), sig.substitute_types(&substitution)))
            .collect();

        let specialized_class = ClassInfo {
            name: specialized_name.clone(),
            type_params: vec![], // Specialized classes are not generic
            parent_class: class_info.parent_class.clone(),
            parent_class_type_args: vec![], // Specialized classes don't need parent type args
            fields: specialized_fields,
            methods: specialized_methods,
            virtual_methods: specialized_virtual_methods, // Now properly specialized
            static_methods: specialized_static_methods,
            is_public: class_info.is_public, // Preserve visibility from original
            doc: class_info.doc.clone(), // Preserve documentation
        };

        // Store the specialized class
        self.specialized_classes.insert(specialized_name.clone(), specialized_class);
        self.instantiations.insert(key, specialized_name.clone());

        Ok(specialized_name)
    }

    /// Get or create a specialized version of a generic enum
    pub fn specialize_enum(&mut self, enum_info: &EnumInfo, type_args: &[HirType]) -> Result<String, DiagnosticError> {
        // If not generic, return original name
        if enum_info.type_params.is_empty() {
            return Ok(enum_info.name.clone());
        }

        // Check if we already specialized this combination
        let key = (enum_info.name.clone(), type_args.to_vec());
        if let Some(specialized_name) = self.instantiations.get(&key) {
            return Ok(specialized_name.clone());
        }

        // Validate type argument count
        if enum_info.type_params.len() != type_args.len() {
            return Err(DiagnosticError::Type(
                format!("Enum '{}' expects {} type arguments, got {}",
                    enum_info.name, enum_info.type_params.len(), type_args.len())
            ));
        }

        // Create type substitution map
        let mut substitution = TypeSubstitution::new();
        for (param_name, concrete_type) in enum_info.type_params.iter().zip(type_args.iter()) {
            substitution.insert(param_name.clone(), concrete_type.clone());
        }

        // Generate specialized name using predictable mangling
        let specialized_name = Self::generate_specialized_name(&enum_info.name, type_args);

        // Create specialized enum info
        let specialized_variants: HashMap<String, Vec<HirType>> = enum_info.variants.iter()
            .map(|(name, field_types)| {
                let specialized_fields = field_types.iter()
                    .map(|ty| ty.substitute_types(&substitution))
                    .collect();
                (name.clone(), specialized_fields)
            })
            .collect();

        let specialized_methods: HashMap<String, FunctionSignature> = enum_info.methods.iter()
            .map(|(name, sig)| (name.clone(), sig.substitute_types(&substitution)))
            .collect();

        let specialized_enum = EnumInfo {
            name: specialized_name.clone(),
            type_params: vec![], // Specialized enums are not generic
            variants: specialized_variants,
            variant_docs: enum_info.variant_docs.clone(), // Preserve variant documentation
            methods: specialized_methods,
            is_public: enum_info.is_public, // Preserve visibility from original
            doc: enum_info.doc.clone(), // Preserve documentation
        };

        // Store the specialized enum
        self.specialized_enums.insert(specialized_name.clone(), specialized_enum);
        self.instantiations.insert(key, specialized_name.clone());

        Ok(specialized_name)
    }

    /// Get or create a specialized version of a generic function
    pub fn specialize_function(&mut self, func_sig: &FunctionSignature, func_name: &str, type_args: &[HirType]) -> Result<String, DiagnosticError> {
        eprintln!("DEBUG specialize_function: func_name={}, type_params={}, type_args={}",
                  func_name, func_sig.type_params.len(), type_args.len());

        // If not generic, return original name
        if func_sig.type_params.is_empty() {
            return Ok(func_name.to_string());
        }

        // Check if we already specialized this combination
        let key = (func_name.to_string(), type_args.to_vec());
        if let Some(specialized_name) = self.instantiations.get(&key) {
            eprintln!("DEBUG specialize_function: Returning cached specialization: {}", specialized_name);
            return Ok(specialized_name.clone());
        }

        // Validate type argument count
        if func_sig.type_params.len() != type_args.len() {
            return Err(DiagnosticError::Type(
                format!("Function '{}' expects {} type arguments, got {}",
                    func_name, func_sig.type_params.len(), type_args.len())
            ));
        }

        // Create type substitution map
        let mut substitution = TypeSubstitution::new();
        for (param_name, concrete_type) in func_sig.type_params.iter().zip(type_args.iter()) {
            substitution.insert(param_name.clone(), concrete_type.clone());
        }

        // Generate specialized name using predictable mangling
        let specialized_name = Self::generate_specialized_name(func_name, type_args);

        // Create specialized function signature
        let specialized_params: Vec<(String, HirType)> = func_sig.params.iter()
            .map(|(name, ty)| (name.clone(), ty.substitute_types(&substitution)))
            .collect();

        let specialized_return = func_sig.return_type.substitute_types(&substitution);

        let specialized_func = FunctionSignature {
            type_params: vec![], // Specialized functions are not generic
            params: specialized_params,
            default_values: func_sig.default_values.clone(), // Keep default values from original
            return_type: specialized_return,
            is_mutable: func_sig.is_mutable,
            is_public: func_sig.is_public,
            doc: func_sig.doc.clone(), // Preserve documentation
        };

        // Store the specialized function
        self.specialized_functions.insert(specialized_name.clone(), specialized_func);
        self.instantiations.insert(key.clone(), specialized_name.clone());

        eprintln!("DEBUG specialize_function: Created new specialization: {} with type args: {:?}",
                  specialized_name, type_args);

        Ok(specialized_name)
    }

    /// Get all specialized classes generated so far
    pub fn get_specialized_classes(&self) -> &HashMap<String, ClassInfo> {
        &self.specialized_classes
    }

    /// Get all specialized enums generated so far
    pub fn get_specialized_enums(&self) -> &HashMap<String, EnumInfo> {
        &self.specialized_enums
    }

    /// Get all specialized functions generated so far
    pub fn get_specialized_functions(&self) -> &HashMap<String, FunctionSignature> {
        &self.specialized_functions
    }

    /// Get generic instantiations grouped by base name
    pub fn get_instantiations_by_name(&self) -> HashMap<String, Vec<Vec<HirType>>> {
        eprintln!("DEBUG get_instantiations_by_name: instantiations.len()={}", self.instantiations.len());

        let mut result: HashMap<String, Vec<Vec<HirType>>> = HashMap::new();

        for ((base_name, type_args), _specialized_name) in &self.instantiations {
            eprintln!("DEBUG get_instantiations_by_name: base_name={}, type_args={:?}", base_name, type_args);
            result.entry(base_name.clone())
                .or_insert_with(Vec::new)
                .push(type_args.clone());
        }

        eprintln!("DEBUG get_instantiations_by_name: result.len()={}", result.len());
        result
    }
}
