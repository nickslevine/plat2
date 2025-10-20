/// Statement code generation for the Plat code generator
/// Handles all statement types including let, var, return, if, while, for, concurrent blocks

use plat_ast::{self as ast, Statement, Expression, Type as AstType, Literal};
use plat_hir::HirType;
use plat_diags::Span;
use cranelift_codegen::ir::types::*;
use cranelift_codegen::ir::{
    AbiParam, Value, InstBuilder, condcodes::IntCC,
};
use cranelift_codegen::isa::CallConv;
use cranelift_frontend::{FunctionBuilder, Variable};
use cranelift_module::{Linkage, FuncId, Module};
use cranelift_object::ObjectModule;
use std::collections::HashMap;

use crate::{CodeGenerator, CodegenError, VariableType, ClassMetadata};

impl CodeGenerator {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn generate_statement_helper(
        builder: &mut FunctionBuilder,
        statement: &Statement,
        variables: &mut HashMap<String, Variable>,
        variable_types: &mut HashMap<String, VariableType>,
        variable_counter: &mut u32,
        functions: &HashMap<String, FuncId>,
        module: &mut ObjectModule,
        string_counter: &mut usize,
        class_metadata: &HashMap<String, ClassMetadata>,
        type_aliases: &HashMap<String, AstType>,
        function_name: &str,
        function_return_type: &Option<AstType>,
        test_mode: bool,
        symbol_table: Option<&plat_hir::ModuleSymbolTable>,
        call_site_type_args: &HashMap<Span, Vec<HirType>>,
        current_specialized_context: Option<&(String, Vec<HirType>)>
    ) -> Result<bool, CodegenError> {
        match statement {
            Statement::Let { name, ty, value, .. } => {
                let val = Self::generate_expression_with_expected_type(builder, value, Some(ty), variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                let var = Variable::from_u32(*variable_counter);
                *variable_counter += 1;

                // Type annotation is now mandatory
                // For generic classes with type arguments, use specialized name
                let plat_type = Self::ast_type_to_variable_type_with_specialization(type_aliases, ty);
                let cranelift_type = Self::variable_type_to_cranelift_type(&plat_type);

                builder.declare_var(var, cranelift_type);
                builder.def_var(var, val);
                variables.insert(name.clone(), var);
                variable_types.insert(name.clone(), plat_type);
                Ok(false)
            }
            Statement::Var { name, ty, value, .. } => {
                let val = Self::generate_expression_with_expected_type(builder, value, Some(ty), variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                let var = Variable::from_u32(*variable_counter);
                *variable_counter += 1;

                // Type annotation is now mandatory
                // For generic classes with type arguments, use specialized name
                let plat_type = Self::ast_type_to_variable_type_with_specialization(type_aliases, ty);
                let cranelift_type = Self::variable_type_to_cranelift_type(&plat_type);

                builder.declare_var(var, cranelift_type);
                builder.def_var(var, val);
                variables.insert(name.clone(), var);
                variable_types.insert(name.clone(), plat_type);
                Ok(false)
            }
            Statement::Return { value, .. } => {
                if let Some(expr) = value {
                    let val = Self::generate_expression_helper(builder, expr, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    // Special handling for main returning Result/Option
                    if function_name == "main" && function_return_type.as_ref().map_or(false, |ty| Self::is_result_or_option_with_int_return(ty)) {
                        // Extract exit code from Result/Option
                        // Enum layout: discriminant in high 32 bits, value in low 32 bits (for i32)
                        let return_type = function_return_type.as_ref().unwrap();
                        let type_name = if let AstType::Named(name, _, _) = return_type {
                            name.as_str()
                        } else {
                            return Err(CodegenError::UnsupportedFeature("Invalid return type".to_string()));
                        };

                        // Extract discriminant from high 32 bits
                        let disc_64 = builder.ins().ushr_imm(val, 32);
                        let disc = builder.ins().ireduce(I32, disc_64);

                        // Compute expected discriminants
                        let success_disc = if type_name == "Result" {
                            Self::variant_discriminant("Result", "Ok") as i64
                        } else {
                            Self::variant_discriminant("Option", "Some") as i64
                        };
                        let error_disc = if type_name == "Result" {
                            Self::variant_discriminant("Result", "Err") as i64
                        } else {
                            Self::variant_discriminant("Option", "None") as i64
                        };

                        // Create blocks
                        let success_block = builder.create_block();
                        let error_block = builder.create_block();

                        // Check if discriminant matches success variant
                        let expected_success = builder.ins().iconst(I32, success_disc);
                        let is_success = builder.ins().icmp(IntCC::Equal, disc, expected_success);
                        builder.ins().brif(is_success, success_block, &[], error_block, &[]);

                        // Success block: extract value from low 32 bits
                        builder.switch_to_block(success_block);
                        builder.seal_block(success_block);
                        let exit_code = builder.ins().ireduce(I32, val);
                        builder.ins().return_(&[exit_code]);

                        // Error block: return error code (1)
                        builder.switch_to_block(error_block);
                        builder.seal_block(error_block);
                        let error_code = builder.ins().iconst(I32, 1);
                        builder.ins().return_(&[error_code]);
                    } else {
                        // Convert return value type if needed to match function signature
                        // Use the ACTUAL Cranelift type of the value, not the inferred type.
                        // This is crucial for cross-module wrapper functions that call built-ins,
                        // where type inference may incorrectly assume Int32 for function calls.
                        let return_val = if let Some(expected_type) = function_return_type {
                            let actual_cranelift_type = builder.func.dfg.value_type(val);
                            let expected_cranelift_type = match expected_type {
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
                                AstType::Float8(_) => F32,
                                AstType::Float16(_) => F32,
                                AstType::Float32(_) => F32,
                            };

                            // Only perform conversion if the actual types differ
                            if actual_cranelift_type == expected_cranelift_type {
                                // Types already match, no conversion needed
                                val
                            } else {
                                // Types differ, perform appropriate conversion
                                match (actual_cranelift_type, expected_cranelift_type) {
                                    // Convert i32 to i64 (sign extend)
                                    (I32, I64) => builder.ins().sextend(I64, val),
                                    // Convert i64 to i32 (truncate)
                                    (I64, I32) => builder.ins().ireduce(I32, val),
                                    // Convert i8/i16 to i32 (sign extend)
                                    (I8, I32) => builder.ins().sextend(I32, val),
                                    (I16, I32) => builder.ins().sextend(I32, val),
                                    // Convert i8/i16 to i64 (sign extend)
                                    (I8, I64) => builder.ins().sextend(I64, val),
                                    (I16, I64) => builder.ins().sextend(I64, val),
                                    // Float conversions
                                    (F32, F64) => builder.ins().fpromote(F64, val),
                                    (F64, F32) => builder.ins().fdemote(F32, val),
                                    // If types match or we don't have a conversion, use as-is
                                    _ => val,
                                }
                            }
                        } else {
                            val
                        };
                        builder.ins().return_(&[return_val]);
                    }
                } else {
                    builder.ins().return_(&[]);
                }
                Ok(true)
            }
            Statement::Expression(expr) => {
                Self::generate_expression_helper(builder, expr, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                Ok(false)
            }
            Statement::Print { value, .. } => {
                // Generate the value to print
                let val = Self::generate_expression_helper(builder, value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                // Call the print runtime function
                // For now, we need to declare the print function if it's not already declared
                let print_func_name = "plat_print";
                let print_func_id = if let Some(&func_id) = functions.get(print_func_name) {
                    func_id
                } else {
                    // Declare the print function
                    let mut sig = module.make_signature();
                    sig.call_conv = CallConv::SystemV;
                    sig.params.push(AbiParam::new(I64)); // String pointer
                    // print returns void

                    let func_id = module.declare_function(print_func_name, Linkage::Import, &sig)
                        .map_err(CodegenError::ModuleError)?;
                    func_id
                };

                // Get function reference and call it
                let func_ref = module.declare_func_in_func(print_func_id, builder.func);
                builder.ins().call(func_ref, &[val]);

                Ok(false)
            }
            Statement::If { condition, then_branch, else_branch, .. } => {
                // Evaluate condition
                let condition_val = Self::generate_expression_helper(builder, condition, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                // Convert condition to boolean (non-zero = true)
                let _zero = builder.ins().iconst(I32, 0);
                let condition_bool = builder.ins().icmp_imm(IntCC::NotEqual, condition_val, 0);

                // Create blocks
                let then_block = builder.create_block();
                let else_block = builder.create_block();
                let merge_block = builder.create_block();

                // Branch based on condition
                builder.ins().brif(condition_bool, then_block, &[], else_block, &[]);

                // Generate then branch
                builder.switch_to_block(then_block);
                builder.seal_block(then_block);
                let mut then_has_return = false;
                for stmt in &then_branch.statements {
                    then_has_return |= Self::generate_statement_helper(
                        builder, stmt, variables, variable_types, variable_counter,
                        functions, module, string_counter, class_metadata, type_aliases,
                        function_name, function_return_type, test_mode, symbol_table, call_site_type_args, current_specialized_context
            )?;
                }
                if !then_has_return {
                    builder.ins().jump(merge_block, &[]);
                }

                // Generate else branch
                builder.switch_to_block(else_block);
                builder.seal_block(else_block);
                let mut else_has_return = false;
                if let Some(else_block_ast) = else_branch {
                    for stmt in &else_block_ast.statements {
                        else_has_return |= Self::generate_statement_helper(
                            builder, stmt, variables, variable_types, variable_counter,
                            functions, module, string_counter, class_metadata, type_aliases,
                            function_name, function_return_type, test_mode, symbol_table, call_site_type_args, current_specialized_context
            )?;
                    }
                }
                if !else_has_return {
                    builder.ins().jump(merge_block, &[]);
                }

                // Continue with merge block
                builder.switch_to_block(merge_block);
                builder.seal_block(merge_block);

                Ok(then_has_return && else_has_return)
            }
            Statement::While { condition, body, .. } => {
                // Create blocks
                let loop_header = builder.create_block();
                let loop_body = builder.create_block();
                let loop_exit = builder.create_block();

                // Jump to loop header
                builder.ins().jump(loop_header, &[]);

                // Loop header: evaluate condition
                builder.switch_to_block(loop_header);
                let condition_val = Self::generate_expression_helper(builder, condition, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                let _zero = builder.ins().iconst(I32, 0);
                let condition_bool = builder.ins().icmp_imm(IntCC::NotEqual, condition_val, 0);
                builder.ins().brif(condition_bool, loop_body, &[], loop_exit, &[]);

                // Loop body
                builder.switch_to_block(loop_body);
                let mut body_has_return = false;
                for stmt in &body.statements {
                    body_has_return |= Self::generate_statement_helper(
                        builder, stmt, variables, variable_types, variable_counter,
                        functions, module, string_counter, class_metadata, type_aliases,
                        function_name, function_return_type, test_mode, symbol_table, call_site_type_args, current_specialized_context
            )?;
                }
                if !body_has_return {
                    builder.ins().jump(loop_header, &[]);
                }

                // Seal blocks after all predecessors are known
                builder.seal_block(loop_header);
                builder.seal_block(loop_body);

                // Loop exit
                builder.switch_to_block(loop_exit);
                builder.seal_block(loop_exit);

                Ok(false) // while loops don't guarantee return
            }
            Statement::For { variable, iterable, body, .. } => {
                // Check if this is a range-based for loop
                if let Expression::Range { start, end, inclusive, .. } = iterable {
                    // Range-based for loop
                    return Self::generate_range_for_loop(
                        builder, variable, start, end, *inclusive, body,
                        variables, variable_types, variable_counter, functions, module, string_counter, class_metadata, type_aliases,
                        function_name, function_return_type, test_mode, symbol_table, call_site_type_args, current_specialized_context
                    );
                }

                // Check if this is an Iterator<T>-based for loop
                let element_type = Self::infer_element_type(iterable, variable_types, class_metadata);

                // Check if iterable is a class that inherits from Iterator<T>
                if let Expression::Identifier { name, .. } = iterable {
                    if let Some(var_type) = variable_types.get(name) {
                        if let VariableType::Class(class_name) = var_type {
                            // Clone the class name to avoid borrow checker issues
                            let class_name_owned = class_name.clone();
                            // Check if this class inherits from std::iterator::Iterator
                            if Self::class_inherits_from(&class_name_owned, "std::iterator::Iterator", class_metadata) {
                                // Iterator-based for loop
                                return Self::generate_iterator_for_loop(
                                    builder, variable, iterable, body, &class_name_owned, &element_type,
                                    variables, variable_types, variable_counter, functions, module, string_counter,
                                    class_metadata, type_aliases, function_name, function_return_type, test_mode,
                                    symbol_table, call_site_type_args, current_specialized_context
                                );
                            }
                        }
                    }
                }

                // Array-based for loop (existing code)
                // Infer the element type from the iterable expression
                let element_cranelift_type = Self::variable_type_to_cranelift_type(&element_type);

                // Evaluate iterable
                let array_val = Self::generate_expression_helper(builder, iterable, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                // Get array length
                let len_sig = {
                    let mut sig = module.make_signature();
                    sig.call_conv = CallConv::SystemV;
                    sig.params.push(AbiParam::new(I64)); // array pointer
                    sig.returns.push(AbiParam::new(I64)); // length
                    sig
                };

                let len_id = module.declare_function("plat_array_len", Linkage::Import, &len_sig)
                    .map_err(CodegenError::ModuleError)?;
                let len_ref = module.declare_func_in_func(len_id, builder.func);

                let call = builder.ins().call(len_ref, &[array_val]);
                let array_len = builder.inst_results(call)[0];
                let array_len_i32 = builder.ins().ireduce(I32, array_len);

                // Create loop variable for index
                let index_var = Variable::from_u32(*variable_counter);
                *variable_counter += 1;
                builder.declare_var(index_var, I32);
                let zero = builder.ins().iconst(I32, 0);
                builder.def_var(index_var, zero);

                // Create loop variable for element with correct Cranelift type
                let element_var = Variable::from_u32(*variable_counter);
                *variable_counter += 1;
                builder.declare_var(element_var, element_cranelift_type);

                // Store in variables map with proper element type
                let old_variable = variables.insert(variable.clone(), element_var);
                let old_type = variable_types.insert(variable.clone(), element_type.clone());

                // Create blocks
                let loop_header = builder.create_block();
                let loop_body = builder.create_block();
                let loop_exit = builder.create_block();

                // Jump to loop header
                builder.ins().jump(loop_header, &[]);

                // Loop header: check if index < length
                builder.switch_to_block(loop_header);
                let current_index = builder.use_var(index_var);
                let condition = builder.ins().icmp(IntCC::SignedLessThan, current_index, array_len_i32);
                builder.ins().brif(condition, loop_body, &[], loop_exit, &[]);

                // Loop body: get array element and execute statements
                builder.switch_to_block(loop_body);

                // Get array element at current index
                let get_sig = {
                    let mut sig = module.make_signature();
                    sig.call_conv = CallConv::SystemV;
                    sig.params.push(AbiParam::new(I64)); // array pointer
                    sig.params.push(AbiParam::new(I64)); // index
                    sig.returns.push(AbiParam::new(I64)); // element value (now i64 for all types)
                    sig
                };

                let get_id = module.declare_function("plat_array_get", Linkage::Import, &get_sig)
                    .map_err(CodegenError::ModuleError)?;
                let get_ref = module.declare_func_in_func(get_id, builder.func);

                let index_i64 = builder.ins().uextend(I64, current_index);
                let call = builder.ins().call(get_ref, &[array_val, index_i64]);
                let element_val_i64 = builder.inst_results(call)[0];

                // Convert the i64 value to the appropriate type based on element_type
                let element_val = match element_cranelift_type {
                    I32 => {
                        // For i32 types (bool, i32), reduce from i64 to i32
                        builder.ins().ireduce(I32, element_val_i64)
                    }
                    I64 => {
                        // For i64 types (string, arrays, objects, enums), keep as i64
                        element_val_i64
                    }
                    _ => {
                        // Fallback for any other types
                        element_val_i64
                    }
                };

                // Set loop variable to current element
                builder.def_var(element_var, element_val);

                // Execute loop body statements
                let mut body_has_return = false;
                for stmt in &body.statements {
                    body_has_return |= Self::generate_statement_helper(
                        builder, stmt, variables, variable_types, variable_counter,
                        functions, module, string_counter, class_metadata, type_aliases,
                        function_name, function_return_type, test_mode, symbol_table, call_site_type_args, current_specialized_context
            )?;
                }

                // Increment index
                if !body_has_return {
                    let one = builder.ins().iconst(I32, 1);
                    let next_index = builder.ins().iadd(current_index, one);
                    builder.def_var(index_var, next_index);
                    builder.ins().jump(loop_header, &[]);
                }

                // Seal blocks after all predecessors are known
                // Note: Match expressions now seal their continuation blocks themselves,
                // so we don't need to seal the current block here. Just seal the loop blocks.
                builder.seal_block(loop_header);
                builder.seal_block(loop_body);

                // Loop exit
                builder.switch_to_block(loop_exit);
                builder.seal_block(loop_exit);

                // Restore old variable binding if it existed
                if let Some(old_var) = old_variable {
                    variables.insert(variable.clone(), old_var);
                } else {
                    variables.remove(variable);
                }
                if let Some(old_typ) = old_type {
                    variable_types.insert(variable.clone(), old_typ);
                } else {
                    variable_types.remove(variable);
                }

                Ok(false) // for loops don't guarantee return
            }
            Statement::Concurrent { body, .. } => {
                // Execute concurrent block with scope tracking

                // Declare plat_scope_enter function
                let mut enter_sig = module.make_signature();
                enter_sig.call_conv = CallConv::SystemV;
                enter_sig.returns.push(AbiParam::new(I64)); // Returns scope ID

                let enter_func_name = "plat_scope_enter";
                let enter_func_id = if let Some(&func_id) = functions.get(enter_func_name) {
                    func_id
                } else {
                    module.declare_function(enter_func_name, Linkage::Import, &enter_sig)
                        .map_err(CodegenError::ModuleError)?
                };
                let enter_func_ref = module.declare_func_in_func(enter_func_id, builder.func);

                // Call plat_scope_enter to get scope ID
                let call_inst = builder.ins().call(enter_func_ref, &[]);
                let scope_id = builder.inst_results(call_inst)[0];

                // Execute the concurrent block body
                let mut body_returned = false;
                for stmt in &body.statements {
                    let returned = Self::generate_statement_helper(
                        builder,
                        stmt,
                        variables,
                        variable_types,
                        variable_counter,
                        functions,
                        module,
                        string_counter,
                        class_metadata,
                        type_aliases,
                        function_name,
                        function_return_type,
                        test_mode, symbol_table, call_site_type_args, current_specialized_context
            )?;
                    if returned {
                        body_returned = true;
                        break;
                    }
                }

                // Declare plat_scope_exit function
                let mut exit_sig = module.make_signature();
                exit_sig.call_conv = CallConv::SystemV;
                exit_sig.params.push(AbiParam::new(I64)); // Takes scope ID

                let exit_func_name = "plat_scope_exit";
                let exit_func_id = if let Some(&func_id) = functions.get(exit_func_name) {
                    func_id
                } else {
                    module.declare_function(exit_func_name, Linkage::Import, &exit_sig)
                        .map_err(CodegenError::ModuleError)?
                };
                let exit_func_ref = module.declare_func_in_func(exit_func_id, builder.func);

                // Call plat_scope_exit to wait for all spawned tasks
                builder.ins().call(exit_func_ref, &[scope_id]);

                Ok(body_returned)
            }
        }
    }
}
