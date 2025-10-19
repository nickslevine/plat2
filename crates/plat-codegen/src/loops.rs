/// Loop code generation for the Plat code generator
/// Handles range-based for loops and iterator-based for loops

use plat_ast::{self as ast, Expression, Block, Type as AstType};
use plat_hir::HirType;
use plat_diags::Span;
use cranelift_codegen::ir::types::*;
use cranelift_codegen::ir::{
    AbiParam, InstBuilder, condcodes::IntCC,
};
use cranelift_codegen::isa::CallConv;
use cranelift_frontend::{FunctionBuilder, Variable};
use cranelift_module::{Linkage, FuncId, Module};
use cranelift_object::ObjectModule;
use std::collections::HashMap;

use crate::{CodeGenerator, CodegenError, VariableType, ClassMetadata};

impl CodeGenerator {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn generate_range_for_loop(
        builder: &mut FunctionBuilder,
        variable: &str,
        start: &Expression,
        end: &Expression,
        inclusive: bool,
        body: &Block,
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
        // Evaluate start and end expressions
        let start_val = Self::generate_expression_helper(builder, start, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
        let end_val = Self::generate_expression_helper(builder, end, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

        // Infer the integer type from start expression (both should be same type due to HIR check)
        let int_type = Self::infer_expression_type(start, variable_types);
        let cranelift_type = Self::variable_type_to_cranelift_type(&int_type);

        // Create loop variable
        let loop_var = Variable::from_u32(*variable_counter);
        *variable_counter += 1;
        builder.declare_var(loop_var, cranelift_type);
        builder.def_var(loop_var, start_val);

        // Store in variables map
        let old_variable = variables.insert(variable.to_string(), loop_var);
        let old_type = variable_types.insert(variable.to_string(), int_type);

        // Create blocks
        let loop_header = builder.create_block();
        let loop_body = builder.create_block();
        let loop_exit = builder.create_block();

        // Jump to loop header
        builder.ins().jump(loop_header, &[]);

        // Loop header: check condition
        builder.switch_to_block(loop_header);
        let current_val = builder.use_var(loop_var);

        // For inclusive ranges (..=), condition is: current_val <= end_val
        // For exclusive ranges (..), condition is: current_val < end_val
        let condition = if inclusive {
            if cranelift_type == I32 {
                builder.ins().icmp(IntCC::SignedLessThanOrEqual, current_val, end_val)
            } else {
                builder.ins().icmp(IntCC::SignedLessThanOrEqual, current_val, end_val)
            }
        } else {
            if cranelift_type == I32 {
                builder.ins().icmp(IntCC::SignedLessThan, current_val, end_val)
            } else {
                builder.ins().icmp(IntCC::SignedLessThan, current_val, end_val)
            }
        };

        builder.ins().brif(condition, loop_body, &[], loop_exit, &[]);

        // Loop body: execute statements
        builder.switch_to_block(loop_body);

        let mut body_has_return = false;
        for stmt in &body.statements {
            body_has_return |= Self::generate_statement_helper(
                builder, stmt, variables, variable_types, variable_counter,
                functions, module, string_counter, class_metadata, type_aliases,
                function_name, function_return_type, test_mode, symbol_table, call_site_type_args, current_specialized_context
            )?;
        }

        // Increment loop variable
        if !body_has_return {
            let current_val = builder.use_var(loop_var);
            let one = if cranelift_type == I32 {
                builder.ins().iconst(I32, 1)
            } else {
                builder.ins().iconst(I64, 1)
            };
            let next_val = builder.ins().iadd(current_val, one);
            builder.def_var(loop_var, next_val);
            builder.ins().jump(loop_header, &[]);
        }

        // Seal blocks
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
            variables.insert(variable.to_string(), old_var);
        } else {
            variables.remove(variable);
        }
        if let Some(old_typ) = old_type {
            variable_types.insert(variable.to_string(), old_typ);
        } else {
            variable_types.remove(variable);
        }

        Ok(false) // for loops don't guarantee return
    }

    /// Generate code for an Iterator<T>-based for loop
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn generate_iterator_for_loop(
        builder: &mut FunctionBuilder,
        variable: &str,
        iterable: &Expression,
        body: &Block,
        iterator_class_name: &str,
        element_type: &VariableType,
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
        // Evaluate the iterator expression (should be an Iterator<T> object)
        let iterator_val = Self::generate_expression_helper(
            builder, iterable, variables, variable_types, functions, module,
            string_counter, variable_counter, class_metadata, test_mode,
            symbol_table, call_site_type_args, current_specialized_context,
            type_aliases, function_name, function_return_type
        )?;

        // Store iterator in a temporary variable for reuse
        let iterator_var = Variable::from_u32(*variable_counter);
        *variable_counter += 1;
        builder.declare_var(iterator_var, I64);
        builder.def_var(iterator_var, iterator_val);

        // Create loop variable for the element
        let element_cranelift_type = Self::variable_type_to_cranelift_type(element_type);
        let element_var = Variable::from_u32(*variable_counter);
        *variable_counter += 1;
        builder.declare_var(element_var, element_cranelift_type);

        // Store old variable bindings
        let old_variable = variables.insert(variable.to_string(), element_var);
        let old_type = variable_types.insert(variable.to_string(), element_type.clone());

        // Create blocks for the loop
        let loop_header = builder.create_block();
        let loop_body = builder.create_block();
        let loop_exit = builder.create_block();

        // Jump to loop header
        builder.ins().jump(loop_header, &[]);

        // Loop header: call has_next() on the iterator
        builder.switch_to_block(loop_header);
        let iterator_obj = builder.use_var(iterator_var);

        // Call has_next() method - it returns a Bool (i32)
        let has_next_method = format!("{}::has_next", iterator_class_name);
        let has_next_sig = {
            let mut sig = module.make_signature();
            sig.call_conv = CallConv::SystemV;
            sig.params.push(AbiParam::new(I64)); // self pointer
            sig.returns.push(AbiParam::new(I32)); // returns Bool (i32)
            sig
        };

        let has_next_id = module.declare_function(&has_next_method, Linkage::Import, &has_next_sig)
            .map_err(CodegenError::ModuleError)?;
        let has_next_ref = module.declare_func_in_func(has_next_id, builder.func);

        let has_next_call = builder.ins().call(has_next_ref, &[iterator_obj]);
        let has_next_result = builder.inst_results(has_next_call)[0];

        // Branch based on has_next() result
        let zero = builder.ins().iconst(I32, 0);
        let condition = builder.ins().icmp(IntCC::NotEqual, has_next_result, zero);
        builder.ins().brif(condition, loop_body, &[], loop_exit, &[]);

        // Loop body: call next() to get the element
        builder.switch_to_block(loop_body);
        let iterator_obj = builder.use_var(iterator_var);

        // Call next() method - it returns Option<T>
        let next_method = format!("{}::next", iterator_class_name);
        let next_sig = {
            let mut sig = module.make_signature();
            sig.call_conv = CallConv::SystemV;
            sig.params.push(AbiParam::new(I64)); // self pointer
            sig.returns.push(AbiParam::new(I64)); // returns Option<T> (enum)
            sig
        };

        let next_id = module.declare_function(&next_method, Linkage::Import, &next_sig)
            .map_err(CodegenError::ModuleError)?;
        let next_ref = module.declare_func_in_func(next_id, builder.func);

        let next_call = builder.ins().call(next_ref, &[iterator_obj]);
        let option_value = builder.inst_results(next_call)[0];

        // Extract the value from Option<T> by calling __get_enum_data
        // For simplicity, we assume the iterator always returns Some when has_next is true
        // In a full implementation, we'd check the Option tag and handle None
        // For now, we directly extract the field0 from the enum

        // Get the enum data (field0 of Some variant)
        let get_enum_sig = {
            let mut sig = module.make_signature();
            sig.call_conv = CallConv::SystemV;
            sig.params.push(AbiParam::new(I64)); // enum pointer
            sig.params.push(AbiParam::new(I32)); // field index (0 for field0)
            sig.returns.push(AbiParam::new(I64)); // field value
            sig
        };

        let get_enum_id = module.declare_function("__get_enum_data", Linkage::Import, &get_enum_sig)
            .map_err(CodegenError::ModuleError)?;
        let get_enum_ref = module.declare_func_in_func(get_enum_id, builder.func);

        let field_index = builder.ins().iconst(I32, 0); // field0
        let get_enum_call = builder.ins().call(get_enum_ref, &[option_value, field_index]);
        let element_val_i64 = builder.inst_results(get_enum_call)[0];

        // Convert to appropriate type if needed
        let element_val = match element_cranelift_type {
            I32 => builder.ins().ireduce(I32, element_val_i64),
            I64 => element_val_i64,
            _ => element_val_i64,
        };

        // Set the loop variable
        builder.def_var(element_var, element_val);

        // Execute loop body statements
        let mut body_has_return = false;
        for stmt in &body.statements {
            body_has_return |= Self::generate_statement_helper(
                builder, stmt, variables, variable_types, variable_counter,
                functions, module, string_counter, class_metadata, type_aliases,
                function_name, function_return_type, test_mode, symbol_table,
                call_site_type_args, current_specialized_context
            )?;
        }

        // Jump back to loop header to check has_next() again
        if !body_has_return {
            builder.ins().jump(loop_header, &[]);
        }

        // Seal blocks
        builder.seal_block(loop_header);
        builder.seal_block(loop_body);

        // Loop exit
        builder.switch_to_block(loop_exit);
        builder.seal_block(loop_exit);

        // Restore old variable bindings
        if let Some(old_var) = old_variable {
            variables.insert(variable.to_string(), old_var);
        } else {
            variables.remove(variable);
        }
        if let Some(old_typ) = old_type {
            variable_types.insert(variable.to_string(), old_typ);
        } else {
            variable_types.remove(variable);
        }

        Ok(false) // for loops don't guarantee return
    }
}
