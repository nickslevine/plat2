/// Generic specialization for the Plat code generator
/// Handles monomorphization of generic functions and class methods

use plat_ast::{self as ast, Expression, Block, NamedArg, Parameter, Pattern, MatchArm, Statement, Program, Type as AstType};
use plat_hir::HirType;
use plat_diags::Span;
use std::collections::HashMap;

use crate::{CodeGenerator, CodegenError};

impl CodeGenerator {
    /// Generate specialized versions of all generic functions that were instantiated
    pub(crate) fn generate_specialized_functions(&mut self, program: &Program) -> Result<(), CodegenError> {
        eprintln!("DEBUG generate_specialized_functions: Called with {} generic instantiations", self.generic_instantiations.len());

        // Clone the generic_instantiations and cached_generics to avoid borrow checker issues
        let generic_instantiations = self.generic_instantiations.clone();
        let cached_generics = self.cached_generics.clone();

        // For each generic function that was instantiated, generate specialized versions
        for (base_name, type_arg_sets) in &generic_instantiations {
            eprintln!("DEBUG: Generic function '{}' has {} instantiation(s)", base_name, type_arg_sets.len());

            // Find the original generic function in the program or cached generics
            let generic_function = program.functions.iter()
                .find(|f| f.name == *base_name)
                .or_else(|| {
                    // Search in cached generics
                    cached_generics.iter()
                        .find_map(|cached| cached.functions.iter().find(|f| f.name == *base_name))
                });

            if let Some(func) = generic_function {
                // Generate a specialized version for each set of type arguments
                for type_args in type_arg_sets {
                    let specialized_name = Self::mangle_generic_name(base_name, type_args);
                    eprintln!("DEBUG: Generating specialized function: {} (from {})", specialized_name, base_name);

                    // Create type substitution map (type param name -> concrete HirType)
                    let mut type_subst: HashMap<String, HirType> = HashMap::new();
                    for (i, type_param) in func.type_params.iter().enumerate() {
                        if i < type_args.len() {
                            type_subst.insert(type_param.clone(), type_args[i].clone());
                        }
                    }

                    // Create specialized function AST with type substitution
                    let specialized_func = self.specialize_function_ast(func, &type_subst)?;

                    // Declare the specialized function
                    self.declare_function_with_name(&specialized_name, &specialized_func)?;

                    // Generate the specialized function body
                    self.generate_function_with_name(&specialized_name, &specialized_func)?;
                }
            } else {
                eprintln!("WARNING: Generic function '{}' not found in program", base_name);
            }
        }

        Ok(())
    }

    /// Generate specialized versions of generic class methods based on specialized classes
    pub(crate) fn generate_specialized_class_methods(&mut self, program: &Program, all_programs: &[&Program]) -> Result<(), CodegenError> {
        eprintln!("DEBUG generate_specialized_class_methods: Called with {} specialized classes", self.specialized_classes.len());

        // Clone the specialized_classes and cached_generics to avoid borrow checker issues
        let specialized_classes = self.specialized_classes.clone();
        let cached_generics = self.cached_generics.clone();

        // For each specialized class, generate specialized versions of its methods
        for (specialized_name, specialized_class_info) in &specialized_classes {
            eprintln!("DEBUG: Processing specialized class: {}", specialized_name);

            // Extract the base class name from the specialized name (e.g., "Box__mono__Int32" -> "Box")
            let base_name = if let Some(pos) = specialized_name.find("__mono__") {
                &specialized_name[..pos]
            } else {
                specialized_name.as_str()
            };

            // IMPORTANT: Skip generating specialized classes for generics from other modules
            // (they should be imported, not regenerated)
            // Check if this specialization is from a cached generic (cross-module)
            let is_from_cached_generic = cached_generics.iter()
                .any(|cached| cached.classes.iter().any(|c| c.name == base_name || {
                    // Also check with module qualification
                    base_name.ends_with(&format!("::{}", c.name))
                }));

            if is_from_cached_generic {
                eprintln!("DEBUG: Skipping specialized class '{}' - base class '{}' is from cached generic (cross-module)", specialized_name, base_name);
                continue;
            }

            // Find the original generic class in the program or all_programs (NOT cached generics)
            // Need to match both simple names (for classes in current module) and fully qualified names (for cross-module classes)
            let generic_class = program.classes.iter()
                .find(|c| c.name == base_name)
                .or_else(|| {
                    // If not found in current program, search in all programs considering module qualifications
                    all_programs.iter()
                        .find_map(|p| {
                            // Get the module path for this program
                            let module_prefix = if let Some(mod_decl) = &p.module_decl {
                                mod_decl.path.join("::")
                            } else {
                                String::new()
                            };

                            // Search for classes in this program
                            p.classes.iter().find(|c| {
                                // Match either the simple name or the fully qualified name
                                c.name == base_name || {
                                    if !module_prefix.is_empty() {
                                        format!("{}::{}", module_prefix, c.name) == base_name
                                    } else {
                                        false
                                    }
                                }
                            })
                        })
                })
                .or_else(|| {
                    // If not found, search in cached generics
                    cached_generics.iter()
                        .find_map(|cached| cached.classes.iter().find(|c| c.name == base_name))
                });

            if let Some(class) = generic_class {
                eprintln!("DEBUG: Found generic class '{}' with {} methods", base_name, class.methods.len());
                for (i, m) in class.methods.iter().enumerate() {
                    eprintln!("DEBUG:   Method {}: {}", i, m.name);
                }

                // Extract type arguments from specialized class name
                // For "Box__mono__Int32", we need to extract [Int32]
                let type_args = self.extract_type_args_from_specialized_name(specialized_name, &class.type_params)?;

                // Create type substitution map (type param name -> concrete HirType)
                let mut type_subst: HashMap<String, HirType> = HashMap::new();
                for (i, type_param) in class.type_params.iter().enumerate() {
                    if i < type_args.len() {
                        type_subst.insert(type_param.clone(), type_args[i].clone());
                    }
                }

                // Two-pass approach to handle forward references:
                // Pass 1: Declare all specialized methods
                // Pass 2: Generate all method bodies

                let mut specialized_methods = Vec::new();

                // Pass 1: Declare all methods
                for method in &class.methods {
                    eprintln!("DEBUG: Processing method '{}'", method.name);
                    // Skip the init method for now (constructor is handled separately)
                    if method.name == "init" {
                        eprintln!("DEBUG: Skipping init method");
                        continue;
                    }

                    // Create specialized method name by applying monomorphization to the CLASS name, not the method
                    // For a specialized class like "Iterator__mono__Int32", methods should be:
                    // "Iterator__mono__Int32__has_next", not "Iterator__has_next__mono__Int32"
                    let specialized_method_name = format!("{}__{}", specialized_name, method.name);
                    eprintln!("DEBUG: Declaring specialized method: {} (from {}.{})", specialized_method_name, specialized_name, method.name);

                    // Create specialized method AST with type substitution
                    let specialized_method = self.specialize_function_ast(method, &type_subst)?;

                    // Track as method (needs implicit self)
                    self.method_names.insert(specialized_method_name.clone());

                    // Declare the specialized method
                    if let Err(e) = self.declare_function_with_name(&specialized_method_name, &specialized_method) {
                        eprintln!("ERROR: Failed to declare specialized method '{}': {:?}", specialized_method_name, e);
                        return Err(e);
                    }

                    // Store for body generation in pass 2
                    specialized_methods.push((specialized_method_name, specialized_method));
                }

                // Pass 2: Generate all method bodies
                for (specialized_method_name, specialized_method) in &specialized_methods {
                    eprintln!("DEBUG: Generating body for specialized method: {}", specialized_method_name);

                    // Set specialized context before generating method body
                    self.current_specialized_context = Some((base_name.to_string(), type_args.clone()));

                    // Generate the specialized method body
                    if let Err(e) = self.generate_function_with_name(specialized_method_name, specialized_method) {
                        eprintln!("ERROR: Failed to generate specialized method '{}': {:?}", specialized_method_name, e);
                        return Err(e);
                    }

                    // Clear specialized context after generating method body
                    self.current_specialized_context = None;
                    eprintln!("DEBUG: Successfully generated specialized method '{}'", specialized_method_name);
                }
            } else {
                eprintln!("WARNING: Generic class '{}' not found in program", base_name);
            }
        }

        Ok(())
    }

    /// Extract type arguments from a specialized class name
    /// For example: "Box__mono__Int32" with type_params ["T"] -> [HirType::Int32]
    pub(crate) fn extract_type_args_from_specialized_name(&self, specialized_name: &str, type_params: &[String]) -> Result<Vec<HirType>, CodegenError> {
        // Find the "__mono__" marker
        if let Some(pos) = specialized_name.find("__mono__") {
            let type_args_str = &specialized_name[pos + 8..]; // Skip "__mono__"
            let type_arg_parts: Vec<&str> = type_args_str.split("__").collect();

            // Convert each part to HirType using the proper unmangle function
            let type_args: Vec<HirType> = type_arg_parts.iter()
                .map(|part| Self::unmangle_hir_type(part))
                .collect();

            Ok(type_args)
        } else {
            // Not a specialized name, return empty vec
            Ok(vec![])
        }
    }

    /// Convert a mangled type string back to HirType
    pub(crate) fn string_to_hir_type(&self, s: &str) -> Result<HirType, CodegenError> {
        match s {
            "Bool" => Ok(HirType::Bool),
            "Int8" => Ok(HirType::Int8),
            "Int16" => Ok(HirType::Int16),
            "Int32" => Ok(HirType::Int32),
            "Int64" => Ok(HirType::Int64),
            "Float8" => Ok(HirType::Float8),
            "Float16" => Ok(HirType::Float16),
            "Float32" => Ok(HirType::Float32),
            "Float64" => Ok(HirType::Float64),
            "String" => Ok(HirType::String),
            _ if s.starts_with("List_") => {
                let inner_str = &s[5..];
                let inner = self.string_to_hir_type(inner_str)?;
                Ok(HirType::List(Box::new(inner)))
            }
            _ => {
                // Assume it's a class name
                Ok(HirType::Class(s.to_string(), vec![]))
            }
        }
    }

    /// Generate a mangled name for a specialized generic function
    pub(crate) fn mangle_generic_name(base_name: &str, type_args: &[HirType]) -> String {
        if type_args.is_empty() {
            return base_name.to_string();
        }

        let args_str = type_args.iter()
            .map(|arg| Self::mangle_hir_type(arg))
            .collect::<Vec<_>>()
            .join("__");

        format!("{}__mono__{}", base_name, args_str)
    }

    /// Convert a HirType to a mangled string for use in specialized names
    /// This mirrors the logic in plat-hir/src/lib.rs Monomorphizer::mangle_type
    pub(crate) fn mangle_hir_type(ty: &HirType) -> String {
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
            HirType::List(inner) => format!("List_{}", Self::mangle_hir_type(inner)),
            HirType::Dict(k, v) => format!("Dict_{}_{}", Self::mangle_hir_type(k), Self::mangle_hir_type(v)),
            HirType::Set(inner) => format!("Set_{}", Self::mangle_hir_type(inner)),
            HirType::Enum(name, type_args) => {
                if type_args.is_empty() {
                    name.clone()
                } else {
                    let args_str = type_args.iter()
                        .map(|arg| Self::mangle_hir_type(arg))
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
                        .map(|arg| Self::mangle_hir_type(arg))
                        .collect::<Vec<_>>()
                        .join("_");
                    format!("{}_{}", name, args_str)
                }
            }
            HirType::TypeParameter(name) => name.clone(),
            HirType::Newtype(name) => name.clone(),
            HirType::Task(inner) => format!("Task_{}", Self::mangle_hir_type(inner)),
            HirType::Channel(inner) => format!("Channel_{}", Self::mangle_hir_type(inner)),
            HirType::Unit => "Unit".to_string(),
            HirType::Never => "Never".to_string(),
        }
    }

    /// Parse a mangled type name back to HirType
    /// This is the inverse of mangle_hir_type
    pub(crate) fn unmangle_hir_type(mangled: &str) -> HirType {
        // Try primitive types first
        match mangled {
            "Bool" => return HirType::Bool,
            "Int8" => return HirType::Int8,
            "Int16" => return HirType::Int16,
            "Int32" => return HirType::Int32,
            "Int64" => return HirType::Int64,
            "Float8" => return HirType::Float8,
            "Float16" => return HirType::Float16,
            "Float32" => return HirType::Float32,
            "Float64" => return HirType::Float64,
            "String" => return HirType::String,
            "Unit" => return HirType::Unit,
            "Never" => return HirType::Never,
            _ => {}
        }

        // Check for composite types (List, Dict, Set, Option, Result, etc.)
        if let Some(inner) = mangled.strip_prefix("List_") {
            return HirType::List(Box::new(Self::unmangle_hir_type(inner)));
        }
        if let Some(inner) = mangled.strip_prefix("Set_") {
            return HirType::Set(Box::new(Self::unmangle_hir_type(inner)));
        }
        if let Some(inner) = mangled.strip_prefix("Task_") {
            return HirType::Task(Box::new(Self::unmangle_hir_type(inner)));
        }
        if let Some(inner) = mangled.strip_prefix("Channel_") {
            return HirType::Channel(Box::new(Self::unmangle_hir_type(inner)));
        }

        // Handle Dict which has two type parameters: Dict_K_V
        if let Some(rest) = mangled.strip_prefix("Dict_") {
            // Find the split between key and value types
            // This is tricky because types can contain underscores
            // We need to try different split points
            let parts: Vec<&str> = rest.split('_').collect();

            // Try to find a valid split point
            for i in 1..parts.len() {
                let key_str = parts[..i].join("_");
                let val_str = parts[i..].join("_");

                // Try to parse both parts
                let key = Self::unmangle_hir_type(&key_str);
                let val = Self::unmangle_hir_type(&val_str);

                // If both are not just the fallback, we found a valid split
                if !matches!(key, HirType::Class(_, _)) || !matches!(val, HirType::Class(_, _)) {
                    return HirType::Dict(Box::new(key), Box::new(val));
                }
            }
        }

        // Handle enums and classes with type parameters (e.g., Option_String, Pair_Int32_String)
        if let Some(underscore_pos) = mangled.find('_') {
            let base_name = &mangled[..underscore_pos];
            let rest = &mangled[underscore_pos + 1..];

            // Parse remaining type arguments
            let type_args = Self::parse_type_args(rest);

            // Common enums
            if base_name == "Option" || base_name == "Result" {
                return HirType::Enum(base_name.to_string(), type_args);
            }

            // Otherwise assume it's a generic class
            return HirType::Class(base_name.to_string(), type_args);
        }

        // No underscores - could be a non-generic enum or class
        // Default to treating as a class with no type args
        HirType::Class(mangled.to_string(), vec![])
    }

    /// Parse type arguments from mangled string
    /// E.g., "Int32_String" -> [Int32, String]
    /// E.g., "List_Int32_Option_String" -> [List[Int32], Option<String>]
    pub(crate) fn parse_type_args(s: &str) -> Vec<HirType> {
        let parts: Vec<&str> = s.split('_').collect();
        let mut result = Vec::new();
        let mut i = 0;

        while i < parts.len() {
            // Check if this is a composite type
            if i + 1 < parts.len() {
                let combined = parts[i..].join("_");

                // Try to parse as much as possible as a single type
                if parts[i] == "List" || parts[i] == "Set" || parts[i] == "Task" || parts[i] == "Channel" {
                    // These take one type argument
                    if i + 1 < parts.len() {
                        let inner_type = Self::unmangle_hir_type(parts[i + 1]);
                        let composite = match parts[i] {
                            "List" => HirType::List(Box::new(inner_type)),
                            "Set" => HirType::Set(Box::new(inner_type)),
                            "Task" => HirType::Task(Box::new(inner_type)),
                            "Channel" => HirType::Channel(Box::new(inner_type)),
                            _ => unreachable!(),
                        };
                        result.push(composite);
                        i += 2;
                        continue;
                    }
                } else if parts[i] == "Dict" {
                    // Dict takes two type arguments
                    if i + 2 < parts.len() {
                        let key_type = Self::unmangle_hir_type(parts[i + 1]);
                        let val_type = Self::unmangle_hir_type(parts[i + 2]);
                        result.push(HirType::Dict(Box::new(key_type), Box::new(val_type)));
                        i += 3;
                        continue;
                    }
                } else if parts[i] == "Option" || parts[i] == "Result" {
                    // These are enums with type parameters
                    // Option takes 1, Result takes 2
                    if parts[i] == "Option" && i + 1 < parts.len() {
                        let inner_type = Self::unmangle_hir_type(parts[i + 1]);
                        result.push(HirType::Enum("Option".to_string(), vec![inner_type]));
                        i += 2;
                        continue;
                    } else if parts[i] == "Result" && i + 2 < parts.len() {
                        let ok_type = Self::unmangle_hir_type(parts[i + 1]);
                        let err_type = Self::unmangle_hir_type(parts[i + 2]);
                        result.push(HirType::Enum("Result".to_string(), vec![ok_type, err_type]));
                        i += 3;
                        continue;
                    }
                }
            }

            // Not a composite type, parse as primitive or simple class
            let ty = Self::unmangle_hir_type(parts[i]);
            result.push(ty);
            i += 1;
        }

        result
    }

    /// Convert HirType to AST Type
    pub(crate) fn hir_type_to_ast_type(hir_ty: &HirType) -> AstType {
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
            HirType::List(inner) => AstType::List(Box::new(Self::hir_type_to_ast_type(inner)), Span::new(0, 0)),
            HirType::Dict(k, v) => AstType::Dict(
                Box::new(Self::hir_type_to_ast_type(k)),
                Box::new(Self::hir_type_to_ast_type(v)),
                Span::new(0, 0)
            ),
            HirType::Set(inner) => AstType::Set(Box::new(Self::hir_type_to_ast_type(inner)), Span::new(0, 0)),
            HirType::Enum(name, type_args) => {
                let args = type_args.iter().map(|arg| Self::hir_type_to_ast_type(arg)).collect();
                AstType::Named(name.clone(), args, Span::new(0, 0))
            }
            HirType::Class(name, type_args) => {
                let args = type_args.iter().map(|arg| Self::hir_type_to_ast_type(arg)).collect();
                AstType::Named(name.clone(), args, Span::new(0, 0))
            }
            HirType::TypeParameter(name) => AstType::Named(name.clone(), vec![], Span::new(0, 0)),
            HirType::Newtype(name) => AstType::Named(name.clone(), vec![], Span::new(0, 0)),
            HirType::Task(inner) => {
                let args = vec![Self::hir_type_to_ast_type(inner)];
                AstType::Named("Task".to_string(), args, Span::new(0, 0))
            }
            HirType::Channel(inner) => {
                let args = vec![Self::hir_type_to_ast_type(inner)];
                AstType::Named("Channel".to_string(), args, Span::new(0, 0))
            }
            HirType::Unit => AstType::Named("Unit".to_string(), vec![], Span::new(0, 0)),
            HirType::Never => AstType::Named("Never".to_string(), vec![], Span::new(0, 0)),
        }
    }

    /// Convert AST Type to HIR Type (simplified version without full context)
    pub(crate) fn ast_type_to_hir_type_simple(ast_ty: &AstType) -> HirType {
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
            AstType::List(inner, _) => HirType::List(Box::new(Self::ast_type_to_hir_type_simple(inner))),
            AstType::Dict(k, v, _) => HirType::Dict(
                Box::new(Self::ast_type_to_hir_type_simple(k)),
                Box::new(Self::ast_type_to_hir_type_simple(v))
            ),
            AstType::Set(inner, _) => HirType::Set(Box::new(Self::ast_type_to_hir_type_simple(inner))),
            AstType::Named(name, type_args, _) => {
                // For named types, we need to determine if it's a class or enum
                // For now, default to class with type arguments
                let args: Vec<HirType> = type_args.iter().map(|arg| Self::ast_type_to_hir_type_simple(arg)).collect();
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

    /// Substitute type parameters in AST Type
    pub(crate) fn substitute_type_in_ast(ast_ty: &AstType, type_subst: &HashMap<String, HirType>) -> AstType {
        match ast_ty {
            // Primitive types don't need substitution
            AstType::Bool(_) | AstType::Int8(_) | AstType::Int16(_) | AstType::Int32(_) | AstType::Int64(_) |
            AstType::Float8(_) | AstType::Float16(_) | AstType::Float32(_) | AstType::Float64(_) | AstType::String(_) => ast_ty.clone(),

            // Recursive types
            AstType::List(inner, _) => AstType::List(Box::new(Self::substitute_type_in_ast(inner, type_subst)), Span::new(0, 0)),
            AstType::Dict(k, v, _) => AstType::Dict(
                Box::new(Self::substitute_type_in_ast(k, type_subst)),
                Box::new(Self::substitute_type_in_ast(v, type_subst)),
                Span::new(0, 0)
            ),
            AstType::Set(inner, _) => AstType::Set(Box::new(Self::substitute_type_in_ast(inner, type_subst)), Span::new(0, 0)),

            // Named types: check if it's a type parameter that needs substitution
            AstType::Named(name, args, _) => {
                if args.is_empty() && type_subst.contains_key(name) {
                    // This is a type parameter - substitute it
                    Self::hir_type_to_ast_type(&type_subst[name])
                } else {
                    // Regular named type or generic with args - recurse on args
                    let new_args = args.iter()
                        .map(|arg| Self::substitute_type_in_ast(arg, type_subst))
                        .collect();
                    AstType::Named(name.clone(), new_args, Span::new(0, 0))
                }
            }
        }
    }

    /// Substitute types in an expression recursively
    /// This handles type annotations in match arm bindings and other places
    pub(crate) fn substitute_types_in_expression(expr: &Expression, type_subst: &HashMap<String, HirType>) -> Expression {
        match expr {
            Expression::Match { value, arms, span } => {
                // Substitute types in the value being matched
                let new_value = Box::new(Self::substitute_types_in_expression(value, type_subst));

                // Substitute types in each match arm
                let new_arms = arms.iter().map(|arm| {
                    let new_pattern = match &arm.pattern {
                        Pattern::EnumVariant { enum_name, variant, bindings, span: pat_span } => {
                            // Substitute types in bindings
                            let new_bindings = bindings.iter().map(|(name, ty)| {
                                (name.clone(), Self::substitute_type_in_ast(ty, type_subst))
                            }).collect();

                            Pattern::EnumVariant {
                                enum_name: enum_name.clone(),
                                variant: variant.clone(),
                                bindings: new_bindings,
                                span: pat_span.clone(),
                            }
                        }
                        // Other patterns don't have type annotations, so just clone
                        Pattern::Identifier { .. } | Pattern::Literal(_) => arm.pattern.clone(),
                    };

                    // Recursively substitute in the arm body
                    let new_body = Self::substitute_types_in_expression(&arm.body, type_subst);

                    MatchArm {
                        pattern: new_pattern,
                        body: new_body,
                        span: arm.span.clone(),
                    }
                }).collect();

                Expression::Match {
                    value: new_value,
                    arms: new_arms,
                    span: span.clone(),
                }
            }
            Expression::Block(block) => {
                // Substitute types in block statements
                let new_statements = block.statements.iter()
                    .map(|stmt| Self::substitute_types_in_statement(stmt, type_subst))
                    .collect();
                Expression::Block(Block {
                    statements: new_statements,
                    span: block.span.clone(),
                })
            }
            Expression::If { condition, then_branch, else_branch, span } => {
                Expression::If {
                    condition: Box::new(Self::substitute_types_in_expression(condition, type_subst)),
                    then_branch: Box::new(Self::substitute_types_in_expression(then_branch, type_subst)),
                    else_branch: else_branch.as_ref().map(|e| Box::new(Self::substitute_types_in_expression(e, type_subst))),
                    span: span.clone(),
                }
            }
            Expression::Binary { left, op, op_span, right, span } => {
                Expression::Binary {
                    left: Box::new(Self::substitute_types_in_expression(left, type_subst)),
                    op: op.clone(),
                    op_span: op_span.clone(),
                    right: Box::new(Self::substitute_types_in_expression(right, type_subst)),
                    span: span.clone(),
                }
            }
            Expression::Unary { op, op_span, operand, span } => {
                Expression::Unary {
                    op: op.clone(),
                    op_span: op_span.clone(),
                    operand: Box::new(Self::substitute_types_in_expression(operand, type_subst)),
                    span: span.clone(),
                }
            }
            Expression::Call { function, args, type_args, span } => {
                let new_args = args.iter().map(|arg| {
                    NamedArg {
                        name: arg.name.clone(),
                        value: Self::substitute_types_in_expression(&arg.value, type_subst),
                        span: arg.span.clone(),
                    }
                }).collect();
                Expression::Call {
                    function: function.clone(),
                    args: new_args,
                    type_args: type_args.clone(),
                    span: span.clone(),
                }
            }
            Expression::MethodCall { object, method, args, type_args, span } => {
                let new_args = args.iter().map(|arg| {
                    NamedArg {
                        name: arg.name.clone(),
                        value: Self::substitute_types_in_expression(&arg.value, type_subst),
                        span: arg.span.clone(),
                    }
                }).collect();
                Expression::MethodCall {
                    object: Box::new(Self::substitute_types_in_expression(object, type_subst)),
                    method: method.clone(),
                    args: new_args,
                    type_args: type_args.clone(),
                    span: span.clone(),
                }
            }
            Expression::Index { object, index, span } => {
                Expression::Index {
                    object: Box::new(Self::substitute_types_in_expression(object, type_subst)),
                    index: Box::new(Self::substitute_types_in_expression(index, type_subst)),
                    span: span.clone(),
                }
            }
            Expression::MemberAccess { object, member, span } => {
                Expression::MemberAccess {
                    object: Box::new(Self::substitute_types_in_expression(object, type_subst)),
                    member: member.clone(),
                    span: span.clone(),
                }
            }
            Expression::EnumConstructor { enum_name, variant, args, span } => {
                let new_args = args.iter().map(|arg| {
                    NamedArg {
                        name: arg.name.clone(),
                        value: Self::substitute_types_in_expression(&arg.value, type_subst),
                        span: arg.span.clone(),
                    }
                }).collect();
                Expression::EnumConstructor {
                    enum_name: enum_name.clone(),
                    variant: variant.clone(),
                    args: new_args,
                    span: span.clone(),
                }
            }
            Expression::ConstructorCall { class_name, args, span } => {
                let new_args = args.iter().map(|arg| {
                    NamedArg {
                        name: arg.name.clone(),
                        value: Self::substitute_types_in_expression(&arg.value, type_subst),
                        span: arg.span.clone(),
                    }
                }).collect();
                Expression::ConstructorCall {
                    class_name: class_name.clone(),
                    args: new_args,
                    span: span.clone(),
                }
            }
            Expression::Try { expression, span } => {
                Expression::Try {
                    expression: Box::new(Self::substitute_types_in_expression(expression, type_subst)),
                    span: span.clone(),
                }
            }
            Expression::Cast { value, target_type, span } => {
                Expression::Cast {
                    value: Box::new(Self::substitute_types_in_expression(value, type_subst)),
                    target_type: Self::substitute_type_in_ast(target_type, type_subst),
                    span: span.clone(),
                }
            }
            // For other expressions, just clone (literals, identifiers, etc.)
            _ => expr.clone(),
        }
    }

    /// Substitute types in a statement recursively
    pub(crate) fn substitute_types_in_statement(stmt: &Statement, type_subst: &HashMap<String, HirType>) -> Statement {
        match stmt {
            Statement::Let { name, ty, value, span } => {
                Statement::Let {
                    name: name.clone(),
                    ty: Self::substitute_type_in_ast(ty, type_subst),
                    value: Self::substitute_types_in_expression(value, type_subst),
                    span: span.clone(),
                }
            }
            Statement::Var { name, ty, value, span } => {
                Statement::Var {
                    name: name.clone(),
                    ty: Self::substitute_type_in_ast(ty, type_subst),
                    value: Self::substitute_types_in_expression(value, type_subst),
                    span: span.clone(),
                }
            }
            // For other statements, just clone for now
            _ => stmt.clone(),
        }
    }

    /// Create a specialized version of a generic function with type substitution
    pub(crate) fn specialize_function_ast(&self, func: &ast::Function, type_subst: &HashMap<String, HirType>) -> Result<ast::Function, CodegenError> {
        // Substitute types in parameters
        let specialized_params: Vec<Parameter> = func.params.iter().map(|param| {
            Parameter {
                name: param.name.clone(),
                name_span: param.name_span.clone(),
                ty: Self::substitute_type_in_ast(&param.ty, type_subst),
                default_value: param.default_value.as_ref().map(|expr| Self::substitute_types_in_expression(expr, type_subst)),
                span: param.span.clone(),
            }
        }).collect();

        // Substitute types in return type
        let specialized_return_type = func.return_type.as_ref().map(|ty| Self::substitute_type_in_ast(ty, type_subst));

        // Substitute types in function body
        let specialized_body = Block {
            statements: func.body.statements.iter()
                .map(|stmt| Self::substitute_types_in_statement(stmt, type_subst))
                .collect(),
            span: func.body.span.clone(),
        };

        // Create specialized function (without type parameters)
        Ok(ast::Function {
            name: func.name.clone(), // Name will be mangled by caller
            type_params: vec![], // Specialized functions are not generic
            params: specialized_params,
            return_type: specialized_return_type,
            body: specialized_body,
            is_mutable: func.is_mutable,
            is_virtual: func.is_virtual,
            is_override: func.is_override,
            is_public: func.is_public,
            is_static: func.is_static,
            doc: func.doc.clone(), // Preserve doc comments in specialized functions
            span: func.span.clone(),
        })
    }
}
