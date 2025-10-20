/// Function code generation for the Plat code generator
/// Handles function declaration and generation

use plat_ast::{self as ast, Type as AstType};
use plat_diags::Span;
use plat_hir::HirType;
use cranelift_codegen::ir::types::*;
use cranelift_codegen::ir::{
    AbiParam, InstBuilder, MemFlags,
};
use cranelift_codegen::isa::CallConv;
use cranelift_codegen::Context;
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_module::{Linkage, Module, FuncId};
use std::collections::HashMap;

use crate::{CodeGenerator, CodegenError, VariableType};

impl CodeGenerator {
    /// Create a Cranelift signature for a regular function
    pub(crate) fn create_function_signature(&self, params: &[(String, ast::Type)], return_type: &Option<ast::Type>) -> cranelift_module::ModuleResult<cranelift_codegen::ir::Signature> {
        let mut sig = self.module.make_signature();
        sig.call_conv = CallConv::SystemV;

        // Add parameters
        for (_name, param_type) in params {
            let cranelift_type = self.ast_type_to_cranelift(param_type);
            sig.params.push(AbiParam::new(cranelift_type));
        }

        // Add return type if present (None means Unit/void)
        if let Some(ret_ty) = return_type {
            if *ret_ty != ast::Type::Named("Unit".to_string(), vec![], Span::new(0, 0)) {
                let return_cranelift = self.ast_type_to_cranelift(ret_ty);
                sig.returns.push(AbiParam::new(return_cranelift));
            }
        }

        Ok(sig)
    }

    /// Create a Cranelift signature for a method (includes implicit self parameter unless static)
    pub(crate) fn create_method_signature(&self, params: &[(String, ast::Type)], return_type: &Option<ast::Type>, is_static: bool) -> cranelift_module::ModuleResult<cranelift_codegen::ir::Signature> {
        let mut sig = self.module.make_signature();
        sig.call_conv = CallConv::SystemV;

        // Add implicit self parameter (skip for static methods)
        if !is_static {
            sig.params.push(AbiParam::new(I64));
        }

        // Add other parameters
        for (_name, param_type) in params {
            let cranelift_type = self.ast_type_to_cranelift(param_type);
            sig.params.push(AbiParam::new(cranelift_type));
        }

        // Add return type if present (None means Unit/void)
        if let Some(ret_ty) = return_type {
            if *ret_ty != ast::Type::Named("Unit".to_string(), vec![], Span::new(0, 0)) {
                let return_cranelift = self.ast_type_to_cranelift(ret_ty);
                sig.returns.push(AbiParam::new(return_cranelift));
            }
        }

        Ok(sig)
    }

    /// Declare a function (wrapper that applies name mangling)
    pub(crate) fn declare_function(&mut self, function: &ast::Function) -> Result<(), CodegenError> {
        let mangled_name = self.mangle_function_name(&function.name);
        self.declare_function_with_name(&mangled_name, function)
    }

    /// Declare a function with an explicit name (used for specialized functions)
    pub(crate) fn declare_function_with_name(&mut self, name: &str, function: &ast::Function) -> Result<(), CodegenError> {
        let mut sig = self.module.make_signature();

        // Set calling convention
        sig.call_conv = CallConv::SystemV;

        // Add implicit self parameter for enum and class methods
        // Only add self parameter if this function is in our method_names set
        // This distinguishes between:
        //   - Enum/class methods (e.g., "Option::Some", "Point__get_x") -> need self
        //   - Cross-module functions (e.g., "std::test::hello") -> no self
        if self.method_names.contains(name) {
            // This is an enum or class method, add self parameter (i64 pointer/value)
            sig.params.push(AbiParam::new(I64));
        }

        // Add parameters
        for param in &function.params {
            let param_type = self.ast_type_to_cranelift(&param.ty);
            sig.params.push(AbiParam::new(param_type));
        }

        // Add return type
        if let Some(return_type) = &function.return_type {
            // Special handling for main returning Result/Option
            if (function.name == "main" || name == "main") && Self::is_result_or_option_with_int_return(return_type) {
                // Main with Result<Int*, E> or Option<Int*> returns i32 exit code
                sig.returns.push(AbiParam::new(I32));
            } else {
                let ret_type = self.ast_type_to_cranelift(return_type);
                sig.returns.push(AbiParam::new(ret_type));
            }
        } else if function.name == "init" || name.ends_with("__init") {
            // Init methods return a pointer to the class instance (I64)
            sig.returns.push(AbiParam::new(I64));
        } else if function.name == "main" || name == "main" {
            // Main function returns i32 (exit code) if no return type specified
            sig.returns.push(AbiParam::new(I32));
        }

        eprintln!("DEBUG: Declaring function {} with {} params, {} returns", name, sig.params.len(), sig.returns.len());

        // Use Preemptible linkage for specialized class methods (weak linkage equivalent)
        // to avoid duplicate symbol errors when multiple modules use the same specialization
        let linkage = if name.contains("__mono__") {
            Linkage::Preemptible
        } else {
            Linkage::Export
        };

        let func_id = self.module.declare_function(name, linkage, &sig)
            .map_err(CodegenError::ModuleError)?;

        self.functions.insert(name.to_string(), func_id);

        Ok(())
    }

    /// Generate a function (wrapper that applies name mangling)
    pub(crate) fn generate_function(&mut self, function: &ast::Function) -> Result<(), CodegenError> {
        let mangled_name = self.mangle_function_name(&function.name);
        self.generate_function_with_name(&mangled_name, function)
    }

    /// Generate a function with an explicit name (used for specialized functions)
    pub(crate) fn generate_function_with_name(&mut self, name: &str, function: &ast::Function) -> Result<(), CodegenError> {
        eprintln!("DEBUG: Generating function {}", name);
        let func_id = self.functions[name];

        // Get function signature
        let sig = self.module.declarations().get_function_decl(func_id).signature.clone();
        eprintln!("DEBUG: Function {} has {} statements in body", name, function.body.statements.len());

        // Create the function in Cranelift IR
        self.context.func.signature = sig;

        // Pre-compute parameter types (before creating the builder to avoid borrow conflicts)
        let param_cranelift_types: Vec<Type> = function.params
            .iter()
            .map(|param| self.ast_type_to_cranelift(&param.ty))
            .collect();
        let param_variable_types: Vec<VariableType> = function.params
            .iter()
            .map(|param| self.ast_type_to_variable_type(&param.ty))
            .collect();

        // Create entry block
        let entry_block = self.context.func.dfg.make_block();

        // Create function builder
        let mut builder_context = FunctionBuilderContext::new();
        let mut builder = FunctionBuilder::new(&mut self.context.func, &mut builder_context);
        builder.append_block_params_for_function_params(entry_block);
        builder.switch_to_block(entry_block);
        builder.seal_block(entry_block);

        // Create local variables map for this function
        let mut variables = HashMap::new();
        let mut variable_types = HashMap::new(); // Track original variable types
        let mut variable_counter = 0u32;

        // Add function parameters as variables
        let params = builder.block_params(entry_block).to_vec();

        // Check if this is a class or enum method (has implicit self parameter)
        // Use the method_names set to distinguish methods from cross-module functions
        let has_implicit_self = self.method_names.contains(name);
        let param_offset = if has_implicit_self { 1 } else { 0 };

        // If this is a class/enum method, handle the implicit self parameter
        if has_implicit_self {
            let self_var = Variable::from_u32(variable_counter);
            variable_counter += 1;
            builder.declare_var(self_var, I64); // self is always an I64 pointer
            builder.def_var(self_var, params[0]);
            variables.insert("self".to_string(), self_var);

            // Track self type - for class methods, extract the class name from the method name
            if name.contains("__") {
                // Check if this is a specialized method (contains __mono__)
                let class_name = if name.contains("__mono__") {
                    // For specialized methods like "Container__size__mono__Int32",
                    // extract everything before the method name (which comes before __mono__)
                    // The pattern is: ClassName__MethodName__mono__TypeArgs
                    // We need to extract: ClassName__mono__TypeArgs

                    // Find the __mono__ position
                    if let Some(mono_pos) = name.find("__mono__") {
                        // Find the last __ before __mono__ (that's where the method name starts)
                        let before_mono = &name[..mono_pos];
                        if let Some(last_sep) = before_mono.rfind("__") {
                            // Extract class name and mono suffix
                            let class_base = &name[..last_sep];
                            let mono_suffix = &name[mono_pos..]; // Includes __mono__TypeArgs
                            format!("{}{}", class_base, mono_suffix)
                        } else {
                            // Fallback: just take the first part
                            name.split("__").next().unwrap_or("Unknown").to_string()
                        }
                    } else {
                        name.split("__").next().unwrap_or("Unknown").to_string()
                    }
                } else {
                    // Non-specialized method - just get the base class name
                    name.split("__").next().unwrap_or("Unknown").to_string()
                };
                variable_types.insert("self".to_string(), VariableType::Class(class_name));
            } else {
                // For enum methods
                let enum_name = name.split("::").next().unwrap_or("Unknown");
                variable_types.insert("self".to_string(), VariableType::Enum(enum_name.to_string()));
            }
        }

        // Add user-defined parameters
        for (i, param) in function.params.iter().enumerate() {
            let var = Variable::from_u32(variable_counter);
            variable_counter += 1;

            // Use pre-computed types
            let cranelift_type = param_cranelift_types[i];
            let var_type = param_variable_types[i].clone();

            builder.declare_var(var, cranelift_type);
            builder.def_var(var, params[i + param_offset]);
            variables.insert(param.name.clone(), var);
            variable_types.insert(param.name.clone(), var_type);
        }

        // Special handling for init methods: get self parameter and set up vtable
        let is_init_method = name.ends_with("__init");
        if is_init_method {
            // Extract class name from method name (e.g., "Point__init" -> "Point")
            let class_name = name.strip_suffix("__init").unwrap();

            // Look up class metadata
            if let Some(metadata) = self.class_metadata.get(class_name) {
                let has_vtable = metadata.has_vtable;

                // Init methods now receive self as the first parameter (already allocated)
                // Get the self parameter value
                let class_ptr = params[0];

                // If this class has a vtable, store the vtable pointer at offset 0
                if has_vtable {
                    let vtable_name = format!("{}_vtable", class_name);

                    // Get the address of the vtable global
                    let vtable_data_id = self.module.declare_data(
                        &vtable_name,
                        Linkage::Export,
                        true,
                        false,
                    ).map_err(CodegenError::ModuleError)?;

                    let vtable_ref = self.module.declare_data_in_func(vtable_data_id, builder.func);
                    let vtable_addr = builder.ins().global_value(I64, vtable_ref);

                    // Store vtable pointer at offset 0
                    builder.ins().store(MemFlags::new(), vtable_addr, class_ptr, 0);
                }

                // Create self variable pointing to the allocated memory
                let self_var = Variable::from_u32(variable_counter);
                variable_counter += 1;
                builder.declare_var(self_var, I64);
                builder.def_var(self_var, class_ptr);
                variables.insert("self".to_string(), self_var);
                variable_types.insert("self".to_string(), VariableType::Class(class_name.to_string()));

                eprintln!("DEBUG init: Using pre-allocated instance for class '{}'", class_name);
            }
        }

        // Generate function body - we need to avoid borrowing conflicts
        // Extract the functions HashMap and type_aliases to avoid borrowing self while builder exists
        let functions_copy = self.functions.clone();
        let type_aliases_copy = self.type_aliases.clone();
        let symbol_table = self.symbol_table.as_ref();
        let call_site_type_args_ref = &self.call_site_type_args;

        // Initialize runtime for main function
        if function.name == "main" {
            // Declare plat_runtime_init function
            let mut init_sig = self.module.make_signature();
            init_sig.call_conv = CallConv::SystemV;

            let init_func_id = self.module.declare_function("plat_runtime_init", Linkage::Import, &init_sig)
                .map_err(CodegenError::ModuleError)?;
            let init_func_ref = self.module.declare_func_in_func(init_func_id, builder.func);

            // Call runtime init
            builder.ins().call(init_func_ref, &[]);

            // Call all vtable initialization functions
            // This ensures vtables are populated before any objects are created
            for (class_name, metadata) in &self.class_metadata {
                if metadata.has_vtable && !metadata.virtual_methods.is_empty() {
                    // Skip generic classes (they don't have vtables - only their specialized versions do)
                    // Check if this class is generic by looking it up in the symbol table
                    let is_generic = symbol_table.as_ref()
                        .and_then(|st| st.global_symbols.get(class_name))
                        .and_then(|symbol| {
                            if let plat_hir::Symbol::Class(class_info) = symbol {
                                Some(!class_info.type_params.is_empty())
                            } else {
                                None
                            }
                        })
                        .unwrap_or(false);

                    if is_generic {
                        eprintln!("DEBUG: Skipping vtable init for generic class '{}'", class_name);
                        continue;
                    }

                    let vtable_init_name = format!("{}_vtable_init", class_name);

                    // Declare the vtable init function
                    let mut vtable_init_sig = self.module.make_signature();
                    vtable_init_sig.call_conv = CallConv::SystemV;

                    let vtable_init_id = self.module.declare_function(&vtable_init_name, Linkage::Export, &vtable_init_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let vtable_init_ref = self.module.declare_func_in_func(vtable_init_id, builder.func);

                    // Call the vtable init function
                    builder.ins().call(vtable_init_ref, &[]);
                    eprintln!("DEBUG: Calling vtable init function '{}' from main", vtable_init_name);
                }
            }
        }

        let mut has_return = false;
        for statement in &function.body.statements {
            has_return |= Self::generate_statement_helper(
                &mut builder,
                statement,
                &mut variables,
                &mut variable_types,
                &mut variable_counter,
                &functions_copy,
                &mut self.module,
                &mut self.string_counter,
                &self.class_metadata,
                &type_aliases_copy,
                name,
                &function.return_type,
                self.test_mode,
                symbol_table,
                call_site_type_args_ref,
                self.current_specialized_context.as_ref()
            )?;
        }

        // If no explicit return, add default return
        if !has_return {
            if is_init_method {
                // Init methods must return self
                if let Some(&self_var) = variables.get("self") {
                    let self_val = builder.use_var(self_var);
                    builder.ins().return_(&[self_val]);
                    eprintln!("DEBUG init: Added implicit return of self for init method '{}'", name);
                } else {
                    return Err(CodegenError::UnsupportedFeature(
                        format!("Init method '{}' has no self variable", name)
                    ));
                }
            } else if function.return_type.is_some() || function.name == "main" {
                // Return 0 as default for functions that should return a value
                // Main always needs to return an exit code even if no return type is specified
                let zero = builder.ins().iconst(I32, 0);
                builder.ins().return_(&[zero]);
            } else {
                builder.ins().return_(&[]);
            }
        }

        builder.finalize();

        // Debug: print the generated IR for inspection
        eprintln!("DEBUG: Generated IR for function {}:", name);
        eprintln!("{}", self.context.func);

        // Define the function
        self.module.define_function(func_id, &mut self.context)
            .map_err(|e| {
                eprintln!("ERROR: Failed to define function {}: {:?}", name, e);
                CodegenError::ModuleError(e)
            })?;

        // Clear for next function
        self.context.clear();

        Ok(())
    }
}
