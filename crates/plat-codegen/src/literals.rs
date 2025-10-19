/// Literal code generation for the Plat code generator
/// Handles generation of bool, integer, float, string, array, dict, and set literals

use plat_ast::{self as ast, Expression, Literal, IntType, FloatType, Type as AstType};
use plat_hir::HirType;
use plat_diags::Span;
use cranelift_codegen::ir::types::*;
use std::os::raw::c_char;
use cranelift_codegen::ir::{
    AbiParam, Value, StackSlotData, StackSlotKind, MemFlags, InstBuilder,
};
use cranelift_codegen::isa::CallConv;
use cranelift_frontend::{FunctionBuilder, Variable};
use cranelift_module::{Linkage, FuncId, DataDescription, Module};
use cranelift_object::ObjectModule;
use std::collections::HashMap;

use crate::{CodeGenerator, CodegenError, VariableType, ClassMetadata};

impl CodeGenerator {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn generate_literal(
        builder: &mut FunctionBuilder,
        literal: &Literal,
        variables: &HashMap<String, Variable>,
        variable_types: &HashMap<String, VariableType>,
        functions: &HashMap<String, FuncId>,
        module: &mut ObjectModule,
        string_counter: &mut usize,
        variable_counter: &mut u32,
        class_metadata: &HashMap<String, ClassMetadata>,
        test_mode: bool,
        symbol_table: Option<&plat_hir::ModuleSymbolTable>,
        call_site_type_args: &HashMap<Span, Vec<HirType>>,
        current_specialized_context: Option<&(String, Vec<HirType>)>,
        type_aliases: &HashMap<String, AstType>,
        function_name: &str,
        function_return_type: &Option<AstType>
    ) -> Result<Value, CodegenError> {
        match literal {
            Literal::Bool(b, _) => {
                let val = if *b { 1i64 } else { 0i64 };
                Ok(builder.ins().iconst(I32, val))
            }
            Literal::Integer(i, int_type, _) => {
                match int_type {
                    IntType::I8 => Ok(builder.ins().iconst(I8, *i)),
                    IntType::I16 => Ok(builder.ins().iconst(I16, *i)),
                    IntType::I32 => Ok(builder.ins().iconst(I32, *i)),
                    IntType::I64 => Ok(builder.ins().iconst(I64, *i)),
                }
            }
            Literal::Float(f, float_type, _) => {
                match float_type {
                    FloatType::F8 => Ok(builder.ins().f32const(*f as f32)), // F8 not in Cranelift, use F32
                    FloatType::F16 => Ok(builder.ins().f32const(*f as f32)), // F16 not in Cranelift, use F32
                    FloatType::F32 => Ok(builder.ins().f32const(*f as f32)),
                    FloatType::F64 => Ok(builder.ins().f64const(*f)),
                }
            }
            Literal::String(s, _) => {
                // Allocate string on GC heap using atomic allocation (strings are pointer-free)

                // Declare plat_gc_alloc_atomic function - optimized for pointer-free data
                let gc_alloc_name = "plat_gc_alloc_atomic";
                let gc_alloc_sig = {
                    let mut sig = module.make_signature();
                    sig.call_conv = CallConv::SystemV;
                    sig.params.push(AbiParam::new(I64)); // size parameter
                    sig.returns.push(AbiParam::new(I64)); // returns pointer
                    sig
                };

                let gc_alloc_id = module.declare_function(gc_alloc_name, Linkage::Import, &gc_alloc_sig)
                    .map_err(CodegenError::ModuleError)?;
                let gc_alloc_ref = module.declare_func_in_func(gc_alloc_id, builder.func);

                // Calculate string size (including null terminator)
                let string_size = s.len() + 1;
                let size_val = builder.ins().iconst(I64, string_size as i64);

                // Call plat_gc_alloc_atomic to allocate memory (no pointer scanning needed)
                let call = builder.ins().call(gc_alloc_ref, &[size_val]);
                let string_ptr = builder.inst_results(call)[0];

                // Now we need to copy the string data to the allocated memory
                // For this, we'll create a static string and use memcpy

                // Create a unique string constant name for the source data
                let string_name = format!("str_{}", *string_counter);
                *string_counter += 1;

                // Create string data (null-terminated for C compatibility)
                let mut string_data = s.as_bytes().to_vec();
                string_data.push(0); // null terminator

                // Declare data object for the source string
                let string_id = module.declare_data(&string_name, Linkage::Local, false, false)
                    .map_err(CodegenError::ModuleError)?;

                // Define the string data
                let mut data_desc = DataDescription::new();
                data_desc.define(string_data.into_boxed_slice());
                module.define_data(string_id, &data_desc)
                    .map_err(CodegenError::ModuleError)?;

                // Get a reference to the source string data
                let string_ref = module.declare_data_in_func(string_id, builder.func);
                let source_ptr = builder.ins().symbol_value(I64, string_ref);

                // Declare memcpy function
                let memcpy_sig = {
                    let mut sig = module.make_signature();
                    sig.call_conv = CallConv::SystemV;
                    sig.params.push(AbiParam::new(I64)); // dest
                    sig.params.push(AbiParam::new(I64)); // src
                    sig.params.push(AbiParam::new(I64)); // size
                    sig.returns.push(AbiParam::new(I64)); // returns dest
                    sig
                };

                let memcpy_id = module.declare_function("memcpy", Linkage::Import, &memcpy_sig)
                    .map_err(CodegenError::ModuleError)?;
                let memcpy_ref = module.declare_func_in_func(memcpy_id, builder.func);

                // Call memcpy to copy string data to GC memory
                builder.ins().call(memcpy_ref, &[string_ptr, source_ptr, size_val]);

                Ok(string_ptr)
            }
            Literal::InterpolatedString(parts, _) => {
                if parts.is_empty() {
                    // Empty interpolated string - create empty string constant
                    let string_name = format!("str_{}", *string_counter);
                    *string_counter += 1;

                    let string_data = vec![0u8]; // Just null terminator
                    let string_id = module.declare_data(&string_name, Linkage::Local, false, false)
                        .map_err(CodegenError::ModuleError)?;
                    let mut data_desc = DataDescription::new();
                    data_desc.define(string_data.into_boxed_slice());
                    module.define_data(string_id, &data_desc)
                        .map_err(CodegenError::ModuleError)?;

                    let string_ref = module.declare_data_in_func(string_id, builder.func);
                    return Ok(builder.ins().symbol_value(I64, string_ref));
                }

                // Build template with ${N} placeholders and collect expression values with their types
                let mut template = String::new();
                let mut expression_data = Vec::new(); // Store (value, expression) pairs
                let mut placeholder_count = 0;

                for part in parts {
                    match part {
                        ast::InterpolationPart::Text(text) => {
                            template.push_str(text);
                        }
                        ast::InterpolationPart::Expression(expr) => {
                            template.push_str(&format!("${{{}}}", placeholder_count));
                            placeholder_count += 1;

                            // Generate the expression value
                            let expr_val = Self::generate_expression_helper(
                                builder, expr, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type
            )?;
                            expression_data.push((expr_val, expr.as_ref()));
                        }
                    }
                }

                // Create template string constant
                let template_name = format!("str_{}", *string_counter);
                *string_counter += 1;
                let mut template_data = template.as_bytes().to_vec();
                template_data.push(0); // null terminator

                let template_id = module.declare_data(&template_name, Linkage::Local, false, false)
                    .map_err(CodegenError::ModuleError)?;
                let mut template_desc = DataDescription::new();
                template_desc.define(template_data.into_boxed_slice());
                module.define_data(template_id, &template_desc)
                    .map_err(CodegenError::ModuleError)?;

                let template_ref = module.declare_data_in_func(template_id, builder.func);
                let template_ptr = builder.ins().symbol_value(I64, template_ref);

                // Convert expression values to strings based on their original types
                let mut string_values = Vec::new();
                for (expr_val, expr) in expression_data {
                    let string_val = match expr {
                        // String literals and variables are already string pointers
                        Expression::Literal(Literal::String(_, _)) => expr_val,
                        Expression::Literal(Literal::InterpolatedString(_, _)) => expr_val,
                        // Float literals need to be converted to strings
                        Expression::Literal(Literal::Float(_, FloatType::F32, _)) => {
                            let convert_sig = {
                                let mut sig = module.make_signature();
                                sig.call_conv = CallConv::SystemV;
                                sig.params.push(AbiParam::new(F32));
                                sig.returns.push(AbiParam::new(I64));
                                sig
                            };
                            let convert_id = module.declare_function("plat_f32_to_string", Linkage::Import, &convert_sig)
                                .map_err(CodegenError::ModuleError)?;
                            let convert_ref = module.declare_func_in_func(convert_id, builder.func);
                            let call = builder.ins().call(convert_ref, &[expr_val]);
                            builder.inst_results(call)[0]
                        }
                        Expression::Literal(Literal::Float(_, FloatType::F64, _)) => {
                            let convert_sig = {
                                let mut sig = module.make_signature();
                                sig.call_conv = CallConv::SystemV;
                                sig.params.push(AbiParam::new(F64));
                                sig.returns.push(AbiParam::new(I64));
                                sig
                            };
                            let convert_id = module.declare_function("plat_f64_to_string", Linkage::Import, &convert_sig)
                                .map_err(CodegenError::ModuleError)?;
                            let convert_ref = module.declare_func_in_func(convert_id, builder.func);
                            let call = builder.ins().call(convert_ref, &[expr_val]);
                            builder.inst_results(call)[0]
                        }
                        Expression::Identifier { name, .. } => {
                            // Use the variable type information to determine conversion
                            match variable_types.get(name) {
                                Some(VariableType::String) => {
                                    // String variable, use directly
                                    expr_val
                                }
                                Some(VariableType::Array(_)) => {
                                    // Array variable, convert to string representation
                                    let convert_sig = {
                                        let mut sig = module.make_signature();
                                        sig.call_conv = CallConv::SystemV;
                                        sig.params.push(AbiParam::new(I64));
                                        sig.returns.push(AbiParam::new(I64));
                                        sig
                                    };
                                    let convert_id = module.declare_function("plat_array_to_string", Linkage::Import, &convert_sig)
                                        .map_err(CodegenError::ModuleError)?;
                                    let convert_ref = module.declare_func_in_func(convert_id, builder.func);
                                    let call = builder.ins().call(convert_ref, &[expr_val]);
                                    builder.inst_results(call)[0]
                                }
                                Some(VariableType::Dict) => {
                                    // Dict variable, convert to string representation
                                    let convert_sig = {
                                        let mut sig = module.make_signature();
                                        sig.call_conv = CallConv::SystemV;
                                        sig.params.push(AbiParam::new(I64));
                                        sig.returns.push(AbiParam::new(I64));
                                        sig
                                    };
                                    let convert_id = module.declare_function("plat_dict_to_string", Linkage::Import, &convert_sig)
                                        .map_err(CodegenError::ModuleError)?;
                                    let convert_ref = module.declare_func_in_func(convert_id, builder.func);
                                    let call = builder.ins().call(convert_ref, &[expr_val]);
                                    builder.inst_results(call)[0]
                                }
                                Some(VariableType::Set) => {
                                    // Set variable, convert to string representation
                                    let convert_sig = {
                                        let mut sig = module.make_signature();
                                        sig.call_conv = CallConv::SystemV;
                                        sig.params.push(AbiParam::new(I64));
                                        sig.returns.push(AbiParam::new(I64));
                                        sig
                                    };
                                    let convert_id = module.declare_function("plat_set_to_string", Linkage::Import, &convert_sig)
                                        .map_err(CodegenError::ModuleError)?;
                                    let convert_ref = module.declare_func_in_func(convert_id, builder.func);
                                    let call = builder.ins().call(convert_ref, &[expr_val]);
                                    builder.inst_results(call)[0]
                                }
                                Some(VariableType::Int8) | Some(VariableType::Int16) | Some(VariableType::Int32) | Some(VariableType::Bool) => {
                                    // I8/I16/I32/boolean variable, convert to string
                                    // Need to extend I8/I16 to I32 first
                                    let val_type = builder.func.dfg.value_type(expr_val);
                                    let final_val = if val_type == I8 || val_type == I16 {
                                        builder.ins().sextend(I32, expr_val)
                                    } else {
                                        expr_val
                                    };
                                    let convert_sig = {
                                        let mut sig = module.make_signature();
                                        sig.call_conv = CallConv::SystemV;
                                        sig.params.push(AbiParam::new(I32));
                                        sig.returns.push(AbiParam::new(I64));
                                        sig
                                    };
                                    let convert_id = module.declare_function("plat_i32_to_string", Linkage::Import, &convert_sig)
                                        .map_err(CodegenError::ModuleError)?;
                                    let convert_ref = module.declare_func_in_func(convert_id, builder.func);
                                    let call = builder.ins().call(convert_ref, &[final_val]);
                                    builder.inst_results(call)[0]
                                }
                                Some(VariableType::Int64) => {
                                    // I64 variable, convert to string
                                    let convert_sig = {
                                        let mut sig = module.make_signature();
                                        sig.call_conv = CallConv::SystemV;
                                        sig.params.push(AbiParam::new(I64));
                                        sig.returns.push(AbiParam::new(I64));
                                        sig
                                    };
                                    let convert_id = module.declare_function("plat_i64_to_string", Linkage::Import, &convert_sig)
                                        .map_err(CodegenError::ModuleError)?;
                                    let convert_ref = module.declare_func_in_func(convert_id, builder.func);
                                    let call = builder.ins().call(convert_ref, &[expr_val]);
                                    builder.inst_results(call)[0]
                                }
                                Some(VariableType::Float8) | Some(VariableType::Float16) | Some(VariableType::Float32) => {
                                    // F8/F16/F32 variable, convert to string (using f32)
                                    let convert_sig = {
                                        let mut sig = module.make_signature();
                                        sig.call_conv = CallConv::SystemV;
                                        sig.params.push(AbiParam::new(F32));
                                        sig.returns.push(AbiParam::new(I64));
                                        sig
                                    };
                                    let convert_id = module.declare_function("plat_f32_to_string", Linkage::Import, &convert_sig)
                                        .map_err(CodegenError::ModuleError)?;
                                    let convert_ref = module.declare_func_in_func(convert_id, builder.func);
                                    let call = builder.ins().call(convert_ref, &[expr_val]);
                                    builder.inst_results(call)[0]
                                }
                                Some(VariableType::Float64) => {
                                    // F64 variable, convert to string
                                    let convert_sig = {
                                        let mut sig = module.make_signature();
                                        sig.call_conv = CallConv::SystemV;
                                        sig.params.push(AbiParam::new(F64));
                                        sig.returns.push(AbiParam::new(I64));
                                        sig
                                    };
                                    let convert_id = module.declare_function("plat_f64_to_string", Linkage::Import, &convert_sig)
                                        .map_err(CodegenError::ModuleError)?;
                                    let convert_ref = module.declare_func_in_func(convert_id, builder.func);
                                    let call = builder.ins().call(convert_ref, &[expr_val]);
                                    builder.inst_results(call)[0]
                                }
                                Some(VariableType::Enum(_)) => {
                                    // Enum variable, convert to string representation
                                    let convert_sig = {
                                        let mut sig = module.make_signature();
                                        sig.call_conv = CallConv::SystemV;
                                        sig.params.push(AbiParam::new(I64));
                                        sig.returns.push(AbiParam::new(I64));
                                        sig
                                    };
                                    let convert_id = module.declare_function("plat_enum_to_string", Linkage::Import, &convert_sig)
                                        .map_err(CodegenError::ModuleError)?;
                                    let convert_ref = module.declare_func_in_func(convert_id, builder.func);
                                    let call = builder.ins().call(convert_ref, &[expr_val]);
                                    builder.inst_results(call)[0]
                                }
                                Some(VariableType::Class(_)) => {
                                    // Class variable, convert to string representation
                                    let convert_sig = {
                                        let mut sig = module.make_signature();
                                        sig.call_conv = CallConv::SystemV;
                                        sig.params.push(AbiParam::new(I64));
                                        sig.returns.push(AbiParam::new(I64));
                                        sig
                                    };
                                    let convert_id = module.declare_function("plat_class_to_string", Linkage::Import, &convert_sig)
                                        .map_err(CodegenError::ModuleError)?;
                                    let convert_ref = module.declare_func_in_func(convert_id, builder.func);
                                    let call = builder.ins().call(convert_ref, &[expr_val]);
                                    builder.inst_results(call)[0]
                                }
                                Some(VariableType::Task(_)) => {
                                    // Task variable (task handle), convert to string as i64
                                    let convert_sig = {
                                        let mut sig = module.make_signature();
                                        sig.call_conv = CallConv::SystemV;
                                        sig.params.push(AbiParam::new(I64));
                                        sig.returns.push(AbiParam::new(I64));
                                        sig
                                    };
                                    let convert_id = module.declare_function("plat_i64_to_string", Linkage::Import, &convert_sig)
                                        .map_err(CodegenError::ModuleError)?;
                                    let convert_ref = module.declare_func_in_func(convert_id, builder.func);
                                    let call = builder.ins().call(convert_ref, &[expr_val]);
                                    builder.inst_results(call)[0]
                                }
                                Some(VariableType::Channel(_)) => {
                                    // Channel variable (channel ID), convert to string as i64
                                    let convert_sig = {
                                        let mut sig = module.make_signature();
                                        sig.call_conv = CallConv::SystemV;
                                        sig.params.push(AbiParam::new(I64));
                                        sig.returns.push(AbiParam::new(I64));
                                        sig
                                    };
                                    let convert_id = module.declare_function("plat_i64_to_string", Linkage::Import, &convert_sig)
                                        .map_err(CodegenError::ModuleError)?;
                                    let convert_ref = module.declare_func_in_func(convert_id, builder.func);
                                    let call = builder.ins().call(convert_ref, &[expr_val]);
                                    builder.inst_results(call)[0]
                                }
                                None => {
                                    // Unknown variable type, fall back to runtime type detection
                                    let val_type = builder.func.dfg.value_type(expr_val);
                                    if val_type == I64 {
                                        // Assume it's a string pointer
                                        expr_val
                                    } else if val_type == I8 || val_type == I16 {
                                        // I8/I16 value, sign-extend to I32 then convert to string
                                        let extended_val = builder.ins().sextend(I32, expr_val);
                                        let convert_sig = {
                                            let mut sig = module.make_signature();
                                            sig.call_conv = CallConv::SystemV;
                                            sig.params.push(AbiParam::new(I32));
                                            sig.returns.push(AbiParam::new(I64));
                                            sig
                                        };
                                        let convert_id = module.declare_function("plat_i32_to_string", Linkage::Import, &convert_sig)
                                            .map_err(CodegenError::ModuleError)?;
                                        let convert_ref = module.declare_func_in_func(convert_id, builder.func);
                                        let call = builder.ins().call(convert_ref, &[extended_val]);
                                        builder.inst_results(call)[0]
                                    } else {
                                        // I32 value, convert to string
                                        let convert_sig = {
                                            let mut sig = module.make_signature();
                                            sig.call_conv = CallConv::SystemV;
                                            sig.params.push(AbiParam::new(I32));
                                            sig.returns.push(AbiParam::new(I64));
                                            sig
                                        };
                                        let convert_id = module.declare_function("plat_i32_to_string", Linkage::Import, &convert_sig)
                                            .map_err(CodegenError::ModuleError)?;
                                        let convert_ref = module.declare_func_in_func(convert_id, builder.func);
                                        let call = builder.ins().call(convert_ref, &[expr_val]);
                                        builder.inst_results(call)[0]
                                    }
                                }
                            }
                        }
                        // Array, Dict, and Set expressions need to be converted to strings
                        Expression::Literal(Literal::Array(_, _)) |
                        Expression::Literal(Literal::Dict(_, _)) |
                        Expression::Literal(Literal::Set(_, _)) |
                        Expression::Index { .. } => {
                            // Arrays, dicts, sets and indexing results - convert arrays/dicts/sets to strings, but indexing gives i32
                            let val_type = builder.func.dfg.value_type(expr_val);
                            if val_type == I64 {
                                // This is an array/dict/set pointer, convert to string
                                let convert_sig = {
                                    let mut sig = module.make_signature();
                                    sig.call_conv = CallConv::SystemV;
                                    sig.params.push(AbiParam::new(I64));
                                    sig.returns.push(AbiParam::new(I64));
                                    sig
                                };

                                // Choose the right conversion function based on expression type
                                let function_name = match expr {
                                    Expression::Literal(Literal::Dict(_, _)) => "plat_dict_to_string",
                                    Expression::Literal(Literal::Set(_, _)) => "plat_set_to_string",
                                    _ => "plat_array_to_string", // Arrays and other expressions
                                };

                                let convert_id = module.declare_function(function_name, Linkage::Import, &convert_sig)
                                    .map_err(CodegenError::ModuleError)?;
                                let convert_ref = module.declare_func_in_func(convert_id, builder.func);
                                let call = builder.ins().call(convert_ref, &[expr_val]);
                                builder.inst_results(call)[0]
                            } else {
                                // This is an integer (from indexing or other), convert to string
                                let val_type = builder.func.dfg.value_type(expr_val);
                                let final_val = if val_type == I8 || val_type == I16 {
                                    builder.ins().sextend(I32, expr_val)
                                } else {
                                    expr_val
                                };
                                let convert_sig = {
                                    let mut sig = module.make_signature();
                                    sig.call_conv = CallConv::SystemV;
                                    sig.params.push(AbiParam::new(I32));
                                    sig.returns.push(AbiParam::new(I64));
                                    sig
                                };
                                let convert_id = module.declare_function("plat_i32_to_string", Linkage::Import, &convert_sig)
                                    .map_err(CodegenError::ModuleError)?;
                                let convert_ref = module.declare_func_in_func(convert_id, builder.func);
                                let call = builder.ins().call(convert_ref, &[final_val]);
                                builder.inst_results(call)[0]
                            }
                        }
                        _ => {
                            // For other expressions, check the runtime type
                            let val_type = builder.func.dfg.value_type(expr_val);
                            if val_type == I64 {
                                // Assume it's a string pointer
                                expr_val
                            } else if val_type == F32 {
                                // F32 value, convert to string
                                let convert_sig = {
                                    let mut sig = module.make_signature();
                                    sig.call_conv = CallConv::SystemV;
                                    sig.params.push(AbiParam::new(F32));
                                    sig.returns.push(AbiParam::new(I64));
                                    sig
                                };
                                let convert_id = module.declare_function("plat_f32_to_string", Linkage::Import, &convert_sig)
                                    .map_err(CodegenError::ModuleError)?;
                                let convert_ref = module.declare_func_in_func(convert_id, builder.func);
                                let call = builder.ins().call(convert_ref, &[expr_val]);
                                builder.inst_results(call)[0]
                            } else if val_type == F64 {
                                // F64 value, convert to string
                                let convert_sig = {
                                    let mut sig = module.make_signature();
                                    sig.call_conv = CallConv::SystemV;
                                    sig.params.push(AbiParam::new(F64));
                                    sig.returns.push(AbiParam::new(I64));
                                    sig
                                };
                                let convert_id = module.declare_function("plat_f64_to_string", Linkage::Import, &convert_sig)
                                    .map_err(CodegenError::ModuleError)?;
                                let convert_ref = module.declare_func_in_func(convert_id, builder.func);
                                let call = builder.ins().call(convert_ref, &[expr_val]);
                                builder.inst_results(call)[0]
                            } else if val_type == I8 || val_type == I16 {
                                // I8/I16 value, sign-extend to I32 then convert to string
                                let extended_val = builder.ins().sextend(I32, expr_val);
                                let convert_sig = {
                                    let mut sig = module.make_signature();
                                    sig.call_conv = CallConv::SystemV;
                                    sig.params.push(AbiParam::new(I32));
                                    sig.returns.push(AbiParam::new(I64));
                                    sig
                                };
                                let convert_id = module.declare_function("plat_i32_to_string", Linkage::Import, &convert_sig)
                                    .map_err(CodegenError::ModuleError)?;
                                let convert_ref = module.declare_func_in_func(convert_id, builder.func);
                                let call = builder.ins().call(convert_ref, &[extended_val]);
                                builder.inst_results(call)[0]
                            } else {
                                // I32 value, convert to string
                                let convert_sig = {
                                    let mut sig = module.make_signature();
                                    sig.call_conv = CallConv::SystemV;
                                    sig.params.push(AbiParam::new(I32));
                                    sig.returns.push(AbiParam::new(I64));
                                    sig
                                };
                                let convert_id = module.declare_function("plat_i32_to_string", Linkage::Import, &convert_sig)
                                    .map_err(CodegenError::ModuleError)?;
                                let convert_ref = module.declare_func_in_func(convert_id, builder.func);
                                let call = builder.ins().call(convert_ref, &[expr_val]);
                                builder.inst_results(call)[0]
                            }
                        }
                    };
                    string_values.push(string_val);
                }

                if string_values.is_empty() {
                    // No expressions to interpolate, just return template
                    return Ok(template_ptr);
                }

                // Allocate array for string value pointers
                let ptr_size = std::mem::size_of::<*const c_char>();
                let array_size = ptr_size * string_values.len();
                let gc_alloc_sig = {
                    let mut sig = module.make_signature();
                    sig.call_conv = CallConv::SystemV;
                    sig.params.push(AbiParam::new(I64)); // size
                    sig.returns.push(AbiParam::new(I64)); // pointer
                    sig
                };

                let gc_alloc_id = module.declare_function("plat_gc_alloc", Linkage::Import, &gc_alloc_sig)
                    .map_err(CodegenError::ModuleError)?;
                let gc_alloc_ref = module.declare_func_in_func(gc_alloc_id, builder.func);

                let array_size_val = builder.ins().iconst(I64, array_size as i64);
                let call = builder.ins().call(gc_alloc_ref, &[array_size_val]);
                let values_array = builder.inst_results(call)[0];

                // Store string pointers in array
                for (i, string_val) in string_values.iter().enumerate() {
                    let offset = (i * ptr_size) as i64;
                    let ptr_addr = builder.ins().iadd_imm(values_array, offset);
                    builder.ins().store(cranelift_codegen::ir::MemFlags::new(), *string_val, ptr_addr, 0);
                }

                // Call string interpolation function
                let interpolate_sig = {
                    let mut sig = module.make_signature();
                    sig.call_conv = CallConv::SystemV;
                    sig.params.push(AbiParam::new(I64)); // template_ptr
                    sig.params.push(AbiParam::new(I64)); // values_ptr
                    sig.params.push(AbiParam::new(I64)); // values_count
                    sig.returns.push(AbiParam::new(I64)); // result string
                    sig
                };

                let interpolate_id = module.declare_function("plat_string_interpolate", Linkage::Import, &interpolate_sig)
                    .map_err(CodegenError::ModuleError)?;
                let interpolate_ref = module.declare_func_in_func(interpolate_id, builder.func);

                let count_val = builder.ins().iconst(I64, string_values.len() as i64);
                let call = builder.ins().call(interpolate_ref, &[template_ptr, values_array, count_val]);
                let result = builder.inst_results(call)[0];

                Ok(result)
            }
            Literal::Array(elements, _) => {
                // First, evaluate all elements
                let mut element_values = Vec::new();
                for element in elements {
                    let element_val = Self::generate_expression_helper(builder, element, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    element_values.push(element_val);
                }

                // Create array literal on stack temporarily
                let count = elements.len() as i64;
                let element_size = std::mem::size_of::<i32>() as i64;
                let total_size = count * element_size;

                // Allocate stack space for temporary array data
                let stack_slot = builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, total_size as u32, 4));

                // Store each element to the stack array
                for (i, &element_val) in element_values.iter().enumerate() {
                    let offset = (i as i64) * element_size;
                    let addr = builder.ins().stack_addr(I64, stack_slot, offset as i32);
                    builder.ins().store(MemFlags::new(), element_val, addr, 0);
                }

                // Get pointer to stack array data
                let stack_addr = builder.ins().stack_addr(I64, stack_slot, 0);

                // Declare plat_array_create function
                let create_sig = {
                    let mut sig = module.make_signature();
                    sig.call_conv = CallConv::SystemV;
                    sig.params.push(AbiParam::new(I64)); // elements pointer
                    sig.params.push(AbiParam::new(I64)); // count
                    sig.returns.push(AbiParam::new(I64)); // array pointer
                    sig
                };

                let create_id = module.declare_function("plat_array_create", Linkage::Import, &create_sig)
                    .map_err(CodegenError::ModuleError)?;
                let create_ref = module.declare_func_in_func(create_id, builder.func);

                // Call plat_array_create with stack data and count
                let count_val = builder.ins().iconst(I64, count);
                let call = builder.ins().call(create_ref, &[stack_addr, count_val]);
                let array_ptr = builder.inst_results(call)[0];

                Ok(array_ptr)
            }
            Literal::Dict(pairs, _) => {
                // Process dict literal: {"key": value, "key2": value2}
                let count = pairs.len() as i64;

                if count == 0 {
                    // Empty dict
                    let create_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // keys pointer (null)
                        sig.params.push(AbiParam::new(I64)); // values pointer (null)
                        sig.params.push(AbiParam::new(I64)); // value_types pointer (null)
                        sig.params.push(AbiParam::new(I64)); // count (0)
                        sig.returns.push(AbiParam::new(I64)); // dict pointer
                        sig
                    };

                    let create_id = module.declare_function("plat_dict_create", Linkage::Import, &create_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let create_ref = module.declare_func_in_func(create_id, builder.func);

                    let null_ptr = builder.ins().iconst(I64, 0);
                    let count_val = builder.ins().iconst(I64, 0);
                    let call = builder.ins().call(create_ref, &[null_ptr, null_ptr, null_ptr, count_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Generate arrays for keys, values, and value types
                let mut keys = Vec::new();
                let mut values = Vec::new();
                let mut value_types = Vec::new();

                for (key_expr, value_expr) in pairs {
                    // Evaluate key (must be string)
                    let key_val = Self::generate_expression_helper(builder, key_expr, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    keys.push(key_val);

                    // Evaluate value
                    let value_val = Self::generate_expression_helper(builder, value_expr, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    values.push(value_val);

                    // Determine value type (simplified - assuming i32 values for now)
                    let type_val = match value_expr {
                        Expression::Literal(Literal::Bool(_, _)) => 2u8, // DICT_VALUE_TYPE_BOOL
                        Expression::Literal(Literal::Integer(val, _, _)) => {
                            if *val > i32::MAX as i64 || *val < i32::MIN as i64 {
                                1u8 // DICT_VALUE_TYPE_I64
                            } else {
                                0u8 // DICT_VALUE_TYPE_I32
                            }
                        }
                        Expression::Literal(Literal::String(_, _)) => 3u8, // DICT_VALUE_TYPE_STRING
                        Expression::Literal(Literal::InterpolatedString(_, _)) => 3u8,
                        _ => 0u8, // default to i32
                    };
                    value_types.push(type_val);
                }

                // Create temporary arrays on stack for keys, values, and types
                let keys_size = count * 8; // i64 pointers
                let values_size = count * 8; // i64 values
                let types_size = count * 1; // u8 types

                let keys_slot = builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, keys_size as u32, 8));
                let values_slot = builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, values_size as u32, 8));
                let types_slot = builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, types_size as u32, 1));

                // Store keys, values, and types
                for (i, ((key_val, value_val), type_val)) in keys.iter().zip(values.iter()).zip(value_types.iter()).enumerate() {
                    let offset = (i * 8) as i32;
                    builder.ins().stack_store(*key_val, keys_slot, offset);
                    builder.ins().stack_store(*value_val, values_slot, offset);

                    let type_offset = i as i32;
                    let type_const = builder.ins().iconst(I32, *type_val as i64);
                    builder.ins().stack_store(type_const, types_slot, type_offset);
                }

                // Get stack addresses
                let keys_addr = builder.ins().stack_addr(I64, keys_slot, 0);
                let values_addr = builder.ins().stack_addr(I64, values_slot, 0);
                let types_addr = builder.ins().stack_addr(I64, types_slot, 0);

                // Call plat_dict_create
                let create_sig = {
                    let mut sig = module.make_signature();
                    sig.call_conv = CallConv::SystemV;
                    sig.params.push(AbiParam::new(I64)); // keys pointer
                    sig.params.push(AbiParam::new(I64)); // values pointer
                    sig.params.push(AbiParam::new(I64)); // value_types pointer
                    sig.params.push(AbiParam::new(I64)); // count
                    sig.returns.push(AbiParam::new(I64)); // dict pointer
                    sig
                };

                let create_id = module.declare_function("plat_dict_create", Linkage::Import, &create_sig)
                    .map_err(CodegenError::ModuleError)?;
                let create_ref = module.declare_func_in_func(create_id, builder.func);

                let count_val = builder.ins().iconst(I64, count);
                let call = builder.ins().call(create_ref, &[keys_addr, values_addr, types_addr, count_val]);
                let dict_ptr = builder.inst_results(call)[0];

                Ok(dict_ptr)
            }
            Literal::Set(elements, _) => {
                // Process set literal: Set{element1, element2, element3}
                let count = elements.len() as i64;

                if count == 0 {
                    // Empty set
                    let create_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // values pointer (null)
                        sig.params.push(AbiParam::new(I64)); // value_types pointer (null)
                        sig.params.push(AbiParam::new(I64)); // count (0)
                        sig.returns.push(AbiParam::new(I64)); // set pointer
                        sig
                    };

                    let create_id = module.declare_function("plat_set_create", Linkage::Import, &create_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let create_ref = module.declare_func_in_func(create_id, builder.func);

                    let null_ptr = builder.ins().iconst(I64, 0);
                    let count_val = builder.ins().iconst(I64, 0);
                    let call = builder.ins().call(create_ref, &[null_ptr, null_ptr, count_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Generate arrays for values and value types
                let mut values = Vec::new();
                let mut value_types = Vec::new();

                for element_expr in elements {
                    // Evaluate element
                    let value_val = Self::generate_expression_helper(builder, element_expr, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    values.push(value_val);

                    // Determine value type
                    let type_val = match element_expr {
                        Expression::Literal(Literal::Bool(_, _)) => 2u8, // SET_VALUE_TYPE_BOOL
                        Expression::Literal(Literal::Integer(val, _, _)) => {
                            if *val > i32::MAX as i64 || *val < i32::MIN as i64 {
                                1u8 // SET_VALUE_TYPE_I64
                            } else {
                                0u8 // SET_VALUE_TYPE_I32
                            }
                        }
                        Expression::Literal(Literal::String(_, _)) => 3u8, // SET_VALUE_TYPE_STRING
                        Expression::Literal(Literal::InterpolatedString(_, _)) => 3u8,
                        _ => 0u8, // default to i32
                    };
                    value_types.push(type_val);
                }

                // Create temporary arrays on stack for values and types
                let values_size = count * 8; // i64 values
                let types_size = count * 1; // u8 types

                let values_slot = builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, values_size as u32, 8));
                let types_slot = builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, types_size as u32, 1));

                // Store values and types
                for (i, (value_val, type_val)) in values.iter().zip(value_types.iter()).enumerate() {
                    let offset = (i * 8) as i32;
                    builder.ins().stack_store(*value_val, values_slot, offset);

                    let type_offset = i as i32;
                    let type_const = builder.ins().iconst(I32, *type_val as i64);
                    builder.ins().stack_store(type_const, types_slot, type_offset);
                }

                // Get stack addresses
                let values_addr = builder.ins().stack_addr(I64, values_slot, 0);
                let types_addr = builder.ins().stack_addr(I64, types_slot, 0);

                // Call plat_set_create
                let create_sig = {
                    let mut sig = module.make_signature();
                    sig.call_conv = CallConv::SystemV;
                    sig.params.push(AbiParam::new(I64)); // values pointer
                    sig.params.push(AbiParam::new(I64)); // value_types pointer
                    sig.params.push(AbiParam::new(I64)); // count
                    sig.returns.push(AbiParam::new(I64)); // set pointer
                    sig
                };

                let create_id = module.declare_function("plat_set_create", Linkage::Import, &create_sig)
                    .map_err(CodegenError::ModuleError)?;
                let create_ref = module.declare_func_in_func(create_id, builder.func);

                let count_val = builder.ins().iconst(I64, count);
                let call = builder.ins().call(create_ref, &[values_addr, types_addr, count_val]);
                let set_ptr = builder.inst_results(call)[0];

                Ok(set_ptr)
            }
        }
    }
}
