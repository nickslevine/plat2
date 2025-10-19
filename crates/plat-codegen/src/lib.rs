/// Cranelift-based code generation for the Plat language
/// Generates native machine code from the Plat AST

use plat_ast::{self as ast, BinaryOp, Block, Expression, IntType, Literal, MatchArm, NamedArg, Parameter, Pattern, Program, Statement, UnaryOp, FloatType};
use plat_ast::Type as AstType;
use plat_hir::HirType;
use plat_diags::Span;
use cranelift_codegen::ir::types::*;
use std::os::raw::c_char;
use cranelift_codegen::ir::{
    AbiParam, Value, condcodes::{IntCC, FloatCC}, StackSlotData, StackSlotKind, MemFlags,
};
use cranelift_codegen::isa::CallConv;
use cranelift_codegen::settings::{self, Configurable};
use cranelift_codegen::Context;
use cranelift_codegen::ir::InstBuilder;
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_module::{Linkage, Module, ModuleError, FuncId, DataDescription};
use cranelift_object::{ObjectBuilder, ObjectModule};
use std::collections::{HashMap, HashSet};

/// Track the original Plat types of variables for better codegen decisions
#[derive(Debug, Clone, PartialEq)]
pub enum VariableType {
    Bool,
    Int8,
    Int16,
    Int32,
    Int64,
    Float8,
    Float16,
    Float32,
    Float64,
    String,
    Array(Box<VariableType>), // Array with element type
    Dict,
    Set,
    Class(String), // class name
    Enum(String), // enum name
    Task(Box<VariableType>), // Task<T> with inner type
    Channel(Box<VariableType>), // Channel<T> with element type
}

/// Metadata about a class field
#[derive(Debug, Clone)]
#[allow(dead_code)]
struct ClassField {
    name: String,
    ty: AstType,
    offset: i32,
    cranelift_type: Type,
}

/// Metadata about a virtual method in a class
#[derive(Debug, Clone)]
struct VirtualMethod {
    name: String,
    vtable_index: usize,
    func_id: Option<FuncId>,
}

/// Metadata about a class definition
#[derive(Debug, Clone)]
#[allow(dead_code)]
struct ClassMetadata {
    name: String,
    fields: Vec<ClassField>,
    size: i32,
    parent_class: Option<String>,
    virtual_methods: Vec<VirtualMethod>,
    has_vtable: bool,
}

pub struct CodeGenerator {
    module: ObjectModule,
    context: Context,
    functions: HashMap<String, FuncId>,
    string_counter: usize,
    class_metadata: HashMap<String, ClassMetadata>,
    module_name: Option<String>, // Name of the current module for name mangling
    type_aliases: HashMap<String, AstType>, // Type aliases resolved from program
    newtypes: HashMap<String, AstType>, // Newtypes map to their underlying type
    test_mode: bool, // Whether we're in test mode
    bench_mode: bool, // Whether we're in bench mode
    method_names: HashSet<String>, // Track which functions are enum/class methods (need implicit self)
    symbol_table: Option<plat_hir::ModuleSymbolTable>, // Global symbol table for cross-module function lookups
    generic_instantiations: HashMap<String, Vec<Vec<HirType>>>, // Maps generic function name to list of type arg vectors
    specialized_classes: HashMap<String, plat_hir::ClassInfo>, // Maps specialized class name to ClassInfo
    call_site_type_args: HashMap<Span, Vec<HirType>>, // Maps call site spans to their type arguments
    all_programs: Vec<ast::Program>, // Store all programs for cross-module lookups
    cached_generics: Vec<plat_modules::GenericDefinitions>, // Generic definitions from cached modules
    current_specialized_context: Option<(String, Vec<HirType>)>, // Track (base_class_name, type_args) when generating specialized methods
}

impl CodeGenerator {
    /// Compute the mangled function name for export
    fn mangle_function_name(&self, simple_name: &str) -> String {
        if let Some(mod_name) = &self.module_name {
            // Skip mangling for main function - it must remain "_main" for linking
            if simple_name == "main" {
                return simple_name.to_string();
            }
            format!("{}::{}", mod_name, simple_name)
        } else {
            simple_name.to_string()
        }
    }

    /// Find the actual class that implements a method by walking up the inheritance hierarchy
    /// Returns the class name where the method is actually defined
    fn find_method_implementation(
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
                return Self::find_method_implementation(parent_name, method_name, functions, class_metadata);
            }
        }

        None
    }

    /// Determine the variable type that a match expression returns
    fn determine_match_return_type(arms: &[MatchArm], _variable_types: &HashMap<String, VariableType>) -> VariableType {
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
    fn infer_element_type(iterable: &Expression, variable_types: &HashMap<String, VariableType>, class_metadata: &HashMap<String, ClassMetadata>) -> VariableType {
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

    fn infer_expression_type(expr: &Expression, variable_types: &HashMap<String, VariableType>) -> VariableType {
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
                        let left_type = Self::infer_expression_type(left, variable_types);
                        let right_type = Self::infer_expression_type(right, variable_types);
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

    /// Infer the return type of a block by analyzing return statements
    /// Builds up local variable types as it processes statements
    fn infer_block_return_type(block: &Block, outer_variable_types: &HashMap<String, VariableType>) -> VariableType {
        let mut local_types = outer_variable_types.clone();

        for stmt in &block.statements {
            match stmt {
                Statement::Let { name, ty, .. } | Statement::Var { name, ty, .. } => {
                    // Track locally declared variables - use simplified type mapping
                    let var_type = match ty {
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
                        AstType::List(elem, _) => VariableType::Array(Box::new(Self::ast_to_var_type_simple(elem))),
                        AstType::Dict(_, _, _) => VariableType::Dict,
                        AstType::Set(_, _) => VariableType::Set,
                        AstType::Named(name, _, _) => {
                            if name.starts_with(char::is_uppercase) {
                                VariableType::Class(name.clone())
                            } else {
                                VariableType::Int32 // fallback
                            }
                        }
                    };
                    local_types.insert(name.clone(), var_type);
                }
                Statement::Return { value, .. } => {
                    if let Some(expr) = value {
                        return Self::infer_expression_type(expr, &local_types);
                    }
                }
                _ => {}
            }
        }
        // Default to Int32 if no return found
        VariableType::Int32
    }

    /// Infer the return type of a spawn block (can access symbol table)
    fn infer_spawn_block_return_type(block: &Block, outer_variable_types: &HashMap<String, VariableType>, symbol_table: Option<&plat_hir::ModuleSymbolTable>) -> VariableType {
        let mut local_types = outer_variable_types.clone();

        for stmt in &block.statements {
            match stmt {
                Statement::Let { name, ty, .. } | Statement::Var { name, ty, .. } => {
                    let var_type = match ty {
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
                        AstType::List(elem, _) => VariableType::Array(Box::new(Self::ast_to_var_type_simple(elem))),
                        AstType::Dict(_, _, _) => VariableType::Dict,
                        AstType::Set(_, _) => VariableType::Set,
                        AstType::Named(name, _, _) => {
                            if name.starts_with(char::is_uppercase) {
                                VariableType::Class(name.clone())
                            } else {
                                VariableType::Int32
                            }
                        }
                    };
                    local_types.insert(name.clone(), var_type);
                }
                Statement::Return { value, .. } => {
                    if let Some(expr) = value {
                        return Self::infer_spawn_expression_type(expr, &local_types, symbol_table);
                    }
                }
                _ => {}
            }
        }
        VariableType::Int32
    }

    /// Infer expression type for spawn blocks (can look up function return types from HIR)
    fn infer_spawn_expression_type(expr: &Expression, variable_types: &HashMap<String, VariableType>, symbol_table: Option<&plat_hir::ModuleSymbolTable>) -> VariableType {
        match expr {
            Expression::Call { function, .. } => {
                // Look up the function return type from symbol table
                if let Some(st) = symbol_table {
                    if let Some(symbol) = st.global_symbols.get(function) {
                        if let plat_hir::Symbol::Function(func_sig) = symbol {
                            return Self::hir_type_to_variable_type(&func_sig.return_type);
                        }
                    }
                }
                // Default to Int32 if symbol table not available or function not found
                VariableType::Int32
            }
            _ => {
                // For other expressions, use the existing static method
                Self::infer_expression_type(expr, variable_types)
            }
        }
    }

    /// Convert HIR type to VariableType
    fn hir_type_to_variable_type(hir_type: &plat_hir::HirType) -> VariableType {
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
            HirType::List(elem) => VariableType::Array(Box::new(Self::hir_type_to_variable_type(elem))),
            HirType::Dict(_, _) => VariableType::Dict,
            HirType::Set(_) => VariableType::Set,
            HirType::Class(name, _) => VariableType::Class(name.clone()),
            HirType::Enum(name, _) => VariableType::Enum(name.clone()),
            HirType::Task(inner) => VariableType::Task(Box::new(Self::hir_type_to_variable_type(inner))),
            HirType::Channel(inner) => VariableType::Channel(Box::new(Self::hir_type_to_variable_type(inner))),
            _ => VariableType::Int32, // Default fallback
        }
    }

    /// Helper to convert AstType to VariableType (simplified version without type alias resolution)
    fn ast_to_var_type_simple(ty: &AstType) -> VariableType {
        match ty {
            AstType::Bool(_) => VariableType::Bool,
            AstType::Int32(_) => VariableType::Int32,
            AstType::Int64(_) => VariableType::Int64,
            AstType::String(_) => VariableType::String,
            _ => VariableType::Int32,
        }
    }

    /// Get the spawn function name for a given return type
    fn get_spawn_function_name(return_type: &VariableType) -> &'static str {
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
    fn get_await_function_name(return_type: &VariableType) -> &'static str {
        match return_type {
            VariableType::Bool => "plat_task_await_bool",
            VariableType::Int32 => "plat_task_await_i32",
            VariableType::Int64 => "plat_task_await_i64",
            VariableType::Float32 => "plat_task_await_f32",
            VariableType::Float64 => "plat_task_await_f64",
            VariableType::String => "plat_task_await_string",
            VariableType::Array(_) => "plat_task_await_ptr",
            VariableType::Dict => "plat_task_await_ptr",
            VariableType::Set => "plat_task_await_ptr",
            VariableType::Class(_) => "plat_task_await_ptr",
            VariableType::Enum(_) => "plat_task_await_ptr",
            _ => "plat_task_await_i64", // Default fallback
        }
    }

    /// Find all captured variables in an expression (variables not defined in local_vars)
    fn find_captured_variables(
        expr: &Expression,
        local_vars: &HashMap<String, VariableType>,
        captured: &mut Vec<String>
    ) {
        match expr {
            Expression::Identifier { name, .. } => {
                if !local_vars.contains_key(name) && !captured.contains(name) {
                    captured.push(name.clone());
                }
            }
            Expression::Binary { left, op_span: _, right, .. } => {
                Self::find_captured_variables(left, local_vars, captured);
                Self::find_captured_variables(right, local_vars, captured);
            }
            Expression::Unary { op_span: _, operand, .. } => {
                Self::find_captured_variables(operand, local_vars, captured);
            }
            Expression::Call { args, .. } => {
                // Function name is a string, not an expression, no need to check for captures
                for arg in args {
                    Self::find_captured_variables(&arg.value, local_vars, captured);
                }
            }
            Expression::MethodCall { object, args, .. } => {
                Self::find_captured_variables(object, local_vars, captured);
                for arg in args {
                    Self::find_captured_variables(&arg.value, local_vars, captured);
                }
            }
            Expression::Index { object, index, .. } => {
                Self::find_captured_variables(object, local_vars, captured);
                Self::find_captured_variables(index, local_vars, captured);
            }
            Expression::MemberAccess { object, .. } => {
                Self::find_captured_variables(object, local_vars, captured);
            }
            Expression::Assignment { target, value, .. } => {
                Self::find_captured_variables(target, local_vars, captured);
                Self::find_captured_variables(value, local_vars, captured);
            }
            Expression::If { condition, then_branch, else_branch, .. } => {
                Self::find_captured_variables(condition, local_vars, captured);
                Self::find_captured_variables(then_branch, local_vars, captured);
                if let Some(else_expr) = else_branch {
                    Self::find_captured_variables(else_expr, local_vars, captured);
                }
            }
            Expression::Block(block) => {
                let mut block_locals = local_vars.clone();
                for stmt in &block.statements {
                    Self::find_captured_in_statement(stmt, &mut block_locals, captured);
                }
            }
            Expression::Match { value, arms, .. } => {
                Self::find_captured_variables(value, local_vars, captured);
                for arm in arms {
                    Self::find_captured_variables(&arm.body, local_vars, captured);
                }
            }
            Expression::Cast { value, .. } => {
                Self::find_captured_variables(value, local_vars, captured);
            }
            Expression::Spawn { body, .. } => {
                // Don't recurse into spawn - it has its own scope
                Self::find_captured_variables(body, local_vars, captured);
            }
            _ => {} // Literals and other expressions don't capture
        }
    }

    /// Find captured variables in a statement
    fn find_captured_in_statement(
        stmt: &Statement,
        local_vars: &mut HashMap<String, VariableType>,
        captured: &mut Vec<String>
    ) {
        match stmt {
            Statement::Let { name, value, .. } | Statement::Var { name, value, .. } => {
                Self::find_captured_variables(value, local_vars, captured);
                // Add to local vars (type doesn't matter for capture detection)
                local_vars.insert(name.clone(), VariableType::Int32);
            }
            Statement::Return { value, .. } => {
                if let Some(expr) = value {
                    Self::find_captured_variables(expr, local_vars, captured);
                }
            }
            Statement::Expression(expression) => {
                Self::find_captured_variables(expression, local_vars, captured);
            }
            Statement::For { variable, iterable, body, .. } => {
                Self::find_captured_variables(iterable, local_vars, captured);
                local_vars.insert(variable.clone(), VariableType::Int32);
                for stmt in &body.statements {
                    Self::find_captured_in_statement(stmt, local_vars, captured);
                }
            }
            Statement::While { condition, body, .. } => {
                Self::find_captured_variables(condition, local_vars, captured);
                for stmt in &body.statements {
                    Self::find_captured_in_statement(stmt, local_vars, captured);
                }
            }
            Statement::If { condition, then_branch, else_branch, .. } => {
                Self::find_captured_variables(condition, local_vars, captured);
                for stmt in &then_branch.statements {
                    Self::find_captured_in_statement(stmt, local_vars, captured);
                }
                if let Some(else_block) = else_branch {
                    for stmt in &else_block.statements {
                        Self::find_captured_in_statement(stmt, local_vars, captured);
                    }
                }
            }
            Statement::Concurrent { body, .. } => {
                for stmt in &body.statements {
                    Self::find_captured_in_statement(stmt, local_vars, captured);
                }
            }
            Statement::Print { value, .. } => {
                Self::find_captured_variables(value, local_vars, captured);
            }
        }
    }

    /// Convert a VariableType to the corresponding Cranelift Type
    fn variable_type_to_cranelift_type(var_type: &VariableType) -> Type {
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

    /// Resolve a type alias recursively
    fn resolve_type_alias(&self, ty: &AstType) -> AstType {
        Self::resolve_type_alias_or_newtype(&self.type_aliases, &self.newtypes, ty)
    }

    /// Resolve both type aliases and newtypes to their underlying types
    fn resolve_type_alias_or_newtype(
        type_aliases: &HashMap<String, AstType>,
        newtypes: &HashMap<String, AstType>,
        ty: &AstType
    ) -> AstType {
        match ty {
            AstType::Named(name, type_params, _) if type_params.is_empty() => {
                // Check if this is a newtype first (resolve to underlying type)
                if let Some(resolved) = newtypes.get(name) {
                    // Recursively resolve in case of chained newtypes/aliases
                    Self::resolve_type_alias_or_newtype(type_aliases, newtypes, resolved)
                }
                // Check if this is a type alias
                else if let Some(resolved) = type_aliases.get(name) {
                    // Recursively resolve in case of chained aliases
                    Self::resolve_type_alias_or_newtype(type_aliases, newtypes, resolved)
                } else {
                    ty.clone()
                }
            }
            _ => ty.clone(),
        }
    }

    /// Static version of resolve_type_alias for use in helper methods
    fn resolve_type_alias_static(type_aliases: &HashMap<String, AstType>, ty: &AstType) -> AstType {
        match ty {
            AstType::Named(name, type_params, _) if type_params.is_empty() => {
                // Check if this is a type alias
                if let Some(resolved) = type_aliases.get(name) {
                    // Recursively resolve in case of chained aliases
                    Self::resolve_type_alias_static(type_aliases, resolved)
                } else {
                    ty.clone()
                }
            }
            _ => ty.clone(),
        }
    }

    /// Convert an AST type to a Cranelift type (resolving aliases first)
    fn ast_type_to_cranelift(&self, ty: &AstType) -> Type {
        let resolved_ty = self.resolve_type_alias(ty);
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
    fn hir_type_to_cranelift(ty: &HirType) -> Type {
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

    /// Convert an AST type to a VariableType
    fn ast_type_to_variable_type(&self, ast_type: &AstType) -> VariableType {
        Self::ast_type_to_variable_type_static(&self.type_aliases, ast_type)
    }

    /// Static version of ast_type_to_variable_type for use in helper methods
    fn ast_type_to_variable_type_with_specialization(type_aliases: &HashMap<String, AstType>, ty: &AstType) -> VariableType {
        let resolved_ty = Self::resolve_type_alias_static(type_aliases, ty);
        match &resolved_ty {
            AstType::Named(type_name, type_args, _) if !type_args.is_empty() => {
                // Special case: Task<T> should be VariableType::Task, not Class
                if type_name == "Task" && type_args.len() == 1 {
                    let inner_var_type = Self::ast_type_to_variable_type_static(type_aliases, &type_args[0]);
                    return VariableType::Task(Box::new(inner_var_type));
                }

                // Special case: Channel<T> should be VariableType::Channel, not Class
                if type_name == "Channel" && type_args.len() == 1 {
                    let inner_var_type = Self::ast_type_to_variable_type_static(type_aliases, &type_args[0]);
                    return VariableType::Channel(Box::new(inner_var_type));
                }

                // Check if this is a generic class instantiation (has type arguments)
                // Convert type args to HirType format for mangling
                let hir_type_args: Vec<HirType> = type_args.iter().map(|arg| {
                    // Convert AstType to HirType for mangling
                    Self::ast_type_to_hir_type(arg)
                }).collect();

                // Generate specialized name using the same mangling as HIR
                let specialized_name = Self::mangle_generic_name(type_name, &hir_type_args);
                VariableType::Class(specialized_name)
            }
            _ => Self::ast_type_to_variable_type_static(type_aliases, &resolved_ty)
        }
    }

    fn ast_type_to_hir_type(ast_ty: &AstType) -> HirType {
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
            AstType::List(inner, _) => HirType::List(Box::new(Self::ast_type_to_hir_type(inner))),
            AstType::Dict(k, v, _) => HirType::Dict(
                Box::new(Self::ast_type_to_hir_type(k)),
                Box::new(Self::ast_type_to_hir_type(v))
            ),
            AstType::Set(inner, _) => HirType::Set(Box::new(Self::ast_type_to_hir_type(inner))),
            AstType::Named(name, args, _) => {
                let hir_args = args.iter().map(|arg| Self::ast_type_to_hir_type(arg)).collect();
                HirType::Class(name.clone(), hir_args)
            }
        }
    }

    fn ast_type_to_variable_type_static(type_aliases: &HashMap<String, AstType>, ast_type: &AstType) -> VariableType {
        let resolved_ty = Self::resolve_type_alias_static(type_aliases, ast_type);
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
                let element_var_type = Self::ast_type_to_variable_type_static(type_aliases, &element_type);
                VariableType::Array(Box::new(element_var_type))
            }
            AstType::Dict(_, _, _) => VariableType::Dict,
            AstType::Set(_, _) => VariableType::Set,
            AstType::Named(type_name, type_params, _) => {
                // Check if this is a Task<T> type
                if type_name == "Task" && type_params.len() == 1 {
                    let inner_var_type = Self::ast_type_to_variable_type_static(type_aliases, &type_params[0]);
                    VariableType::Task(Box::new(inner_var_type))
                } else {
                    VariableType::Class(type_name.clone())
                }
            }
        }
    }
    pub fn new() -> Result<Self, CodegenError> {
        // Create ISA for the target platform
        let mut flag_builder = settings::builder();
        flag_builder.set("use_colocated_libcalls", "false")?;
        flag_builder.set("is_pic", "true")?;  // Enable position-independent code for macOS
        let isa_builder = cranelift_codegen::isa::lookup(target_lexicon::HOST)
            .map_err(|_| CodegenError::UnsupportedTarget)?;
        let isa = isa_builder
            .finish(settings::Flags::new(flag_builder))
            .map_err(|_| CodegenError::IsaCreationFailed)?;

        // Create object module
        let object_builder = ObjectBuilder::new(
            isa,
            "plat_program",
            cranelift_module::default_libcall_names(),
        ).map_err(CodegenError::ModuleError)?;
        let module = ObjectModule::new(object_builder);

        Ok(Self {
            module,
            context: Context::new(),
            functions: HashMap::new(),
            string_counter: 0,
            class_metadata: HashMap::new(),
            module_name: None,
            type_aliases: HashMap::new(),
            newtypes: HashMap::new(),
            test_mode: false,
            bench_mode: false,
            method_names: HashSet::new(),
            symbol_table: None,
            generic_instantiations: HashMap::new(),
            specialized_classes: HashMap::new(),
            call_site_type_args: HashMap::new(),
            all_programs: Vec::new(),
            cached_generics: Vec::new(),
            current_specialized_context: None,
        })
    }

    /// Enable test mode for this code generator
    pub fn with_test_mode(mut self) -> Self {
        self.test_mode = true;
        self
    }

    /// Enable bench mode for this code generator
    pub fn with_bench_mode(mut self) -> Self {
        self.bench_mode = true;
        self
    }

    /// Set the global symbol table for cross-module function lookups
    pub fn with_symbol_table(mut self, symbol_table: plat_hir::ModuleSymbolTable) -> Self {
        self.symbol_table = Some(symbol_table);
        self
    }

    /// Set the generic instantiations map from monomorphization
    pub fn with_generic_instantiations(mut self, instantiations: HashMap<String, Vec<Vec<HirType>>>) -> Self {
        self.generic_instantiations = instantiations;
        self
    }

    /// Set the specialized classes map (maps specialized class name to ClassInfo)
    pub fn with_specialized_classes(mut self, classes: HashMap<String, plat_hir::ClassInfo>) -> Self {
        self.specialized_classes = classes;
        self
    }

    /// Set the call site type arguments map (maps call site spans to type arguments)
    pub fn with_call_site_type_args(mut self, call_site_type_args: HashMap<Span, Vec<HirType>>) -> Self {
        self.call_site_type_args = call_site_type_args;
        self
    }

    /// Set the cached generic definitions from stdlib modules
    pub fn with_cached_generics(mut self, cached_generics: Vec<plat_modules::GenericDefinitions>) -> Result<Self, CodegenError> {
        // Build class metadata for generic classes from cached modules
        for generic_defs in &cached_generics {
            let module_prefix = &generic_defs.module_path;
            for class_decl in &generic_defs.classes {
                // Build the fully qualified class name for lookup
                let qualified_name = if module_prefix.is_empty() {
                    class_decl.name.clone()
                } else {
                    format!("{}::{}", module_prefix, class_decl.name)
                };

                // Only add if not already present (avoid duplicates)
                if !self.class_metadata.contains_key(&qualified_name) {
                    // Build metadata with the simple name
                    self.build_class_metadata(class_decl)?;

                    // If we stored it with simple name, also add entry with qualified name
                    if self.class_metadata.contains_key(&class_decl.name) && !self.class_metadata.contains_key(&qualified_name) {
                        let metadata = self.class_metadata.get(&class_decl.name).unwrap().clone();
                        self.class_metadata.insert(qualified_name.clone(), metadata);
                        eprintln!("DEBUG with_cached_generics: Added class metadata for '{}'", qualified_name);
                    }
                }
            }
        }

        self.cached_generics = cached_generics;
        Ok(self)
    }

    /// Sort classes in topological order (parents before children) to ensure proper inheritance
    fn topological_sort_classes(all_programs: &[&ast::Program]) -> Result<Vec<ast::ClassDecl>, CodegenError> {
        use std::collections::{HashMap, HashSet, VecDeque};

        // Collect all class declarations with fully qualified names
        let mut all_classes: HashMap<String, ast::ClassDecl> = HashMap::new();
        let mut name_mapping: HashMap<String, String> = HashMap::new(); // simple name -> qualified name

        for program in all_programs {
            let module_name = program.module_decl.as_ref().map(|m| m.path.join("::"));

            for class_decl in &program.classes {
                let qualified_name = if let Some(ref mod_name) = module_name {
                    format!("{}::{}", mod_name, class_decl.name)
                } else {
                    class_decl.name.clone()
                };

                all_classes.insert(qualified_name.clone(), class_decl.clone());

                // Also map simple name and potential partial qualifications
                name_mapping.insert(class_decl.name.clone(), qualified_name.clone());
                if let Some(ref mod_name) = module_name {
                    // Map both "module::Class" and "std::module::Class" formats
                    let parts: Vec<&str> = mod_name.split("::").collect();
                    if parts.len() > 1 {
                        // For "std::iterator", also map "iterator::Class"
                        let short_module = parts[parts.len() - 1];
                        let short_qualified = format!("{}::{}", short_module, class_decl.name);
                        name_mapping.insert(short_qualified, qualified_name.clone());
                    }
                }
            }
        }

        // Build adjacency list (child -> parent edges) using qualified names
        let mut children_to_parent: HashMap<String, Vec<String>> = HashMap::new();
        let mut parent_to_children: HashMap<String, Vec<String>> = HashMap::new();

        for (qualified_child_name, class_decl) in &all_classes {
            if let Some(ref parent_name) = class_decl.parent_class {
                // Resolve parent name to fully qualified name
                let qualified_parent_name = name_mapping.get(parent_name)
                    .cloned()
                    .unwrap_or_else(|| parent_name.clone());

                children_to_parent
                    .entry(qualified_child_name.clone())
                    .or_insert_with(Vec::new)
                    .push(qualified_parent_name.clone());
                parent_to_children
                    .entry(qualified_parent_name)
                    .or_insert_with(Vec::new)
                    .push(qualified_child_name.clone());
            }
        }

        // Kahn's algorithm for topological sort
        // Count incoming edges (number of parents) for each class
        let mut in_degree: HashMap<String, usize> = HashMap::new();
        for class_name in all_classes.keys() {
            in_degree.insert(
                class_name.clone(),
                children_to_parent.get(class_name).map_or(0, |v| v.len())
            );
        }

        // Start with classes that have no parents
        let mut queue: VecDeque<String> = all_classes
            .keys()
            .filter(|name| in_degree[*name] == 0)
            .cloned()
            .collect();

        let mut sorted_classes = Vec::new();
        let mut visited = HashSet::new();

        while let Some(class_name) = queue.pop_front() {
            if visited.contains(&class_name) {
                continue;
            }
            visited.insert(class_name.clone());

            // Add this class to the sorted list
            if let Some(class_decl) = all_classes.get(&class_name) {
                sorted_classes.push(class_decl.clone());
            }

            // Process children of this class
            if let Some(children) = parent_to_children.get(&class_name) {
                for child in children {
                    let degree = in_degree.get_mut(child).unwrap();
                    *degree -= 1;
                    if *degree == 0 {
                        queue.push_back(child.clone());
                    }
                }
            }
        }

        // Check for cycles
        if sorted_classes.len() != all_classes.len() {
            return Err(CodegenError::UnsupportedFeature(
                "Circular inheritance detected in class hierarchy".to_string()
            ));
        }

        Ok(sorted_classes)
    }

    /// Pre-populate class metadata from multiple programs (for cross-module class references)
    pub fn with_all_programs(mut self, all_programs: &[&ast::Program]) -> Result<Self, CodegenError> {
        // Store all programs for cross-module lookups
        self.all_programs = all_programs.iter().map(|&p| p.clone()).collect();

        eprintln!("DEBUG with_all_programs: Processing {} programs", all_programs.len());

        // Sort classes in dependency order (parents before children)
        eprintln!("DEBUG with_all_programs: Sorting classes...");
        let sorted_classes = Self::topological_sort_classes(all_programs)?;
        eprintln!("DEBUG with_all_programs: Sorted {} classes", sorted_classes.len());

        // Build class metadata in topological order
        for class_decl in &sorted_classes {
            // Only add if not already present (avoid duplicates)
            if !self.class_metadata.contains_key(&class_decl.name) {
                eprintln!("DEBUG with_all_programs: Building metadata for class '{}'", class_decl.name);
                if let Err(e) = self.build_class_metadata(class_decl) {
                    eprintln!("ERROR: Failed to build metadata for class '{}': {:?}", class_decl.name, e);
                    return Err(e);
                }
            }
        }

        for program in all_programs {

            // Pre-declare functions for cross-module calls
            let program_module_name = program.module_decl.as_ref().map(|m| m.path.join("::"));
            for func in &program.functions {
                // Use the mangled name to match what was declared earlier
                // Use the program's module name, not self.module_name
                let func_name = if let Some(ref mod_name) = program_module_name {
                    if func.name == "main" {
                        func.name.clone()
                    } else {
                        format!("{}::{}", mod_name, func.name)
                    }
                } else {
                    func.name.clone()
                };
                if !self.functions.contains_key(&func_name) {
                    // Convert parameters to (String, Type) tuples
                    let params: Vec<(String, ast::Type)> = func.params.iter()
                        .map(|p| (p.name.clone(), p.ty.clone()))
                        .collect();
                    // Create signature for this function
                    let sig = self.create_function_signature(&params, &func.return_type)
                        .map_err(CodegenError::ModuleError)?;
                    // Declare as import (cross-module function)
                    let func_id = self.module.declare_function(&func_name, Linkage::Import, &sig)
                        .map_err(CodegenError::ModuleError)?;
                    self.functions.insert(func_name, func_id);
                }
            }

            // Pre-declare class methods for cross-module calls
            for class_decl in &program.classes {
                for method in &class_decl.methods {
                    let method_name = format!("{}__{}", class_decl.name, method.name);
                    if !self.functions.contains_key(&method_name) {
                        // Convert parameters to (String, Type) tuples
                        let params: Vec<(String, ast::Type)> = method.params.iter()
                            .map(|p| (p.name.clone(), p.ty.clone()))
                            .collect();
                        // Create signature for this method (with implicit self parameter unless static)
                        let sig = self.create_method_signature(&params, &method.return_type, method.is_static)
                            .map_err(CodegenError::ModuleError)?;
                        // Declare as import (cross-module method)
                        let func_id = self.module.declare_function(&method_name, Linkage::Import, &sig)
                            .map_err(CodegenError::ModuleError)?;
                        self.functions.insert(method_name, func_id);
                    }
                }
            }
        }
        Ok(self)
    }

    /// Create a Cranelift signature for a function
    fn create_function_signature(&self, params: &[(String, ast::Type)], return_type: &Option<ast::Type>) -> cranelift_module::ModuleResult<cranelift_codegen::ir::Signature> {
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
    fn create_method_signature(&self, params: &[(String, ast::Type)], return_type: &Option<ast::Type>, is_static: bool) -> cranelift_module::ModuleResult<cranelift_codegen::ir::Signature> {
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

    fn build_specialized_class_metadata(&mut self, program: &Program) -> Result<(), CodegenError> {
        eprintln!("DEBUG build_specialized_class_metadata: Processing {} specialized classes", self.specialized_classes.len());

        for (specialized_name, _class_info) in &self.specialized_classes.clone() {
            eprintln!("DEBUG: Building metadata for specialized class: {}", specialized_name);

            // Extract base class name from specialized name (e.g., "Box__mono__Int32" -> "Box")
            let base_name = if let Some(pos) = specialized_name.find("__mono__") {
                &specialized_name[..pos]
            } else {
                continue;
            };

            // Extract simple class name from qualified base name (e.g., "std::collections::Queue" -> "Queue")
            let simple_base_name = if let Some(pos) = base_name.rfind("::") {
                &base_name[pos + 2..]
            } else {
                base_name
            };

            // Find the base class declaration
            let base_class = program.classes.iter()
                .find(|c| c.name == base_name || c.name == simple_base_name)
                .or_else(|| {
                    // Check cached generics - they store simple names
                    self.cached_generics.iter()
                        .find_map(|cached| cached.classes.iter().find(|c| c.name == simple_base_name))
                });

            if let Some(base_class) = base_class {
                // Extract type arguments from specialized name
                let type_args = self.extract_type_args_from_specialized_name(specialized_name, &base_class.type_params)?;
                eprintln!("DEBUG: Extracted type args for '{}': {:?}", specialized_name, type_args);

                // Build type substitution map
                let mut type_subst: HashMap<String, HirType> = HashMap::new();
                for (i, type_param) in base_class.type_params.iter().enumerate() {
                    if i < type_args.len() {
                        type_subst.insert(type_param.clone(), type_args[i].clone());
                        eprintln!("DEBUG: Type substitution: {} -> {:?}", type_param, type_args[i]);
                    }
                }

                // Build fields with type substitution
                let mut fields = Vec::new();
                let mut current_offset = 0i32;

                // Check if this specialized class has virtual methods (from HIR ClassInfo)
                let class_info = self.specialized_classes.get(specialized_name)
                    .ok_or_else(|| CodegenError::UnsupportedFeature(
                        format!("ClassInfo not found for specialized class '{}'", specialized_name)
                    ))?;

                let has_vtable = !class_info.virtual_methods.is_empty();
                eprintln!("DEBUG: Specialized class '{}' has {} virtual methods, has_vtable = {}",
                    specialized_name, class_info.virtual_methods.len(), has_vtable);

                for field in &base_class.fields {
                    // Substitute type parameters in field type
                    let substituted_type = Self::substitute_type_in_ast(&field.ty, &type_subst);
                    eprintln!("DEBUG: Field '{}': original type = {:?}, substituted type = {:?}", field.name, field.ty, substituted_type);

                    // Determine Cranelift type and size for this field
                    let (cranelift_type, size, alignment) = match &substituted_type {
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
                    };

                    // Align the offset
                    if current_offset % alignment != 0 {
                        current_offset = ((current_offset / alignment) + 1) * alignment;
                    }

                    fields.push(ClassField {
                        name: field.name.clone(),
                        ty: substituted_type.clone(),
                        offset: current_offset,
                        cranelift_type,
                    });
                    eprintln!("DEBUG: Field '{}' added at offset {}, size {}, alignment {}", field.name, current_offset, size, alignment);

                    current_offset += size;
                }

                // Align total size to 8 bytes
                let size = if current_offset % 8 != 0 {
                    ((current_offset / 8) + 1) * 8
                } else {
                    current_offset
                };

                // Build virtual methods metadata from ClassInfo
                let mut virtual_methods = Vec::new();
                if has_vtable {
                    // Collect virtual methods from the ClassInfo and sort by name for consistent ordering
                    let mut vm_names: Vec<_> = class_info.virtual_methods.keys().cloned().collect();
                    vm_names.sort();

                    for (index, method_name) in vm_names.iter().enumerate() {
                        virtual_methods.push(VirtualMethod {
                            name: method_name.clone(),
                            vtable_index: index,
                            func_id: None, // Will be filled in later during method compilation
                        });
                        eprintln!("DEBUG: Added virtual method '{}' at vtable index {} for specialized class '{}'",
                            method_name, index, specialized_name);
                    }
                }

                let metadata = ClassMetadata {
                    name: specialized_name.clone(),
                    fields,
                    size,
                    parent_class: None, // Generic classes don't support inheritance yet
                    virtual_methods,
                    has_vtable,
                };

                self.class_metadata.insert(specialized_name.clone(), metadata);
                eprintln!("DEBUG: Built metadata for specialized class '{}' with {} fields", specialized_name, self.class_metadata.get(specialized_name).unwrap().fields.len());
            } else {
                eprintln!("WARNING: Base class '{}' not found for specialized class '{}'", base_name, specialized_name);
            }
        }

        Ok(())
    }

    fn build_class_metadata(&mut self, class_decl: &ast::ClassDecl) -> Result<(), CodegenError> {
        let mut fields = Vec::new();
        let mut current_offset = 0i32;

        // Check if this class or any parent has virtual methods
        let has_virtual_methods = class_decl.methods.iter().any(|m| m.is_virtual || m.is_override);
        let has_vtable = has_virtual_methods || class_decl.parent_class.is_some();

        // If this class has a vtable, reserve space for vtable pointer at offset 0
        if has_vtable {
            current_offset = 8; // vtable pointer is always 8 bytes
        }

        // If we have a parent class, inherit its fields
        if let Some(parent_name) = &class_decl.parent_class {
            // Try to find parent metadata - parent_name might be "iterator::Iterator" but stored as "std::iterator::Iterator"
            let parent_metadata = self.class_metadata.get(parent_name)
                .or_else(|| {
                    // Try finding by simple class name (last component)
                    let simple_name = parent_name.split("::").last().unwrap_or(parent_name);
                    self.class_metadata.iter()
                        .find(|(k, _)| k.ends_with(&format!("::{}", simple_name)) || k == &simple_name)
                        .map(|(_, v)| v)
                })
                .or_else(|| {
                    // Try exact match with simple name
                    let simple_name = parent_name.split("::").last().unwrap_or(parent_name);
                    self.class_metadata.get(simple_name)
                });

            if let Some(parent_metadata) = parent_metadata {
                // Copy parent's fields (they already have correct offsets including vtable)
                for parent_field in &parent_metadata.fields {
                    fields.push(parent_field.clone());
                }
                current_offset = parent_metadata.size;
            }
        }

        // Add this class's own fields
        for field in &class_decl.fields {
            // Determine Cranelift type and size for this field
            let (cranelift_type, size, alignment) = match &field.ty {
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
                AstType::Float8(_) => (F32, 4, 4), // Using F32 for 8-bit float
                AstType::Float16(_) => (F32, 4, 4), // Using F32 for 16-bit float
                AstType::Float32(_) => (F32, 4, 4),
                AstType::Bool(_) => (I32, 4, 4),
            };

            // Align the offset
            if current_offset % alignment != 0 {
                current_offset = ((current_offset / alignment) + 1) * alignment;
            }

            fields.push(ClassField {
                name: field.name.clone(),
                ty: field.ty.clone(),
                offset: current_offset,
                cranelift_type,
            });

            current_offset += size;
        }

        // Align total size to 8 bytes
        let size = if current_offset % 8 != 0 {
            ((current_offset / 8) + 1) * 8
        } else {
            current_offset
        };

        // Build virtual method table
        let mut virtual_methods = Vec::new();

        // If we have a parent, inherit its virtual methods
        if let Some(parent_name) = &class_decl.parent_class {
            // Try to find parent metadata - same resolution as above
            let parent_metadata = self.class_metadata.get(parent_name)
                .or_else(|| {
                    let simple_name = parent_name.split("::").last().unwrap_or(parent_name);
                    self.class_metadata.iter()
                        .find(|(k, _)| k.ends_with(&format!("::{}", simple_name)) || k == &simple_name)
                        .map(|(_, v)| v)
                })
                .or_else(|| {
                    let simple_name = parent_name.split("::").last().unwrap_or(parent_name);
                    self.class_metadata.get(simple_name)
                });

            if let Some(parent_metadata) = parent_metadata {
                virtual_methods = parent_metadata.virtual_methods.clone();
            }
        }

        // Process this class's methods
        for method in &class_decl.methods {
            if method.is_virtual {
                // New virtual method - add to vtable
                virtual_methods.push(VirtualMethod {
                    name: method.name.clone(),
                    vtable_index: virtual_methods.len(),
                    func_id: None, // Will be filled in later
                });
            } else if method.is_override {
                // Override existing virtual method
                if let Some(vm) = virtual_methods.iter_mut().find(|vm| vm.name == method.name) {
                    // Keep the same vtable_index, update func_id later
                    vm.func_id = None;
                } else {
                    return Err(CodegenError::UnsupportedFeature(
                        format!("Method '{}' marked as override but no virtual method found in parent", method.name)
                    ));
                }
            }
        }

        let metadata = ClassMetadata {
            name: class_decl.name.clone(),
            fields,
            size,
            parent_class: class_decl.parent_class.clone(),
            virtual_methods,
            has_vtable,
        };

        self.class_metadata.insert(class_decl.name.clone(), metadata);
        Ok(())
    }

    fn generate_vtables(&mut self, program: &Program) -> Result<(), CodegenError> {
        // Generate vtable global variables for each class with virtual methods
        // Each vtable is an array of function pointers stored as a global data object

        for class_decl in &program.classes {
            let metadata = self.class_metadata.get(&class_decl.name)
                .ok_or_else(|| CodegenError::UnsupportedFeature(
                    format!("Class metadata not found for '{}'", class_decl.name)
                ))?
                .clone(); // Clone to avoid borrow issues

            if !metadata.has_vtable || metadata.virtual_methods.is_empty() {
                continue; // Skip classes without virtual methods
            }

            // Create vtable data structure
            let vtable_name = format!("{}_vtable", class_decl.name);
            let vtable_size = metadata.virtual_methods.len() * 8; // 8 bytes per function pointer

            // Create a mutable data descriptor for the vtable
            let mut data_desc = DataDescription::new();
            data_desc.define_zeroinit(vtable_size);

            // Note: We can't use direct function relocations in the data section easily
            // Instead, we'll generate an initialization function that populates the vtable at startup
            // This is a common approach for vtables in compilers

            // Declare the vtable data as writable (will be initialized at startup)
            let vtable_data_id = self.module.declare_data(
                &vtable_name,
                Linkage::Export,
                true,  // writable - will be initialized at runtime
                false, // not thread-local
            ).map_err(CodegenError::ModuleError)?;

            self.module.define_data(vtable_data_id, &data_desc)
                .map_err(CodegenError::ModuleError)?;

            eprintln!("DEBUG: Created vtable '{}' with {} entries", vtable_name, metadata.virtual_methods.len());

            // Now generate an initialization function for this vtable
            self.generate_vtable_init_function(&class_decl.name, &metadata)?;
        }

        // Also generate vtables for specialized generic classes
        // Collect specialized class names that need vtables
        let specialized_class_names: Vec<String> = self.class_metadata.iter()
            .filter(|(name, metadata)| {
                // Check if this is a specialized class (contains __mono__)
                name.contains("__mono__") && metadata.has_vtable && !metadata.virtual_methods.is_empty()
            })
            .map(|(name, _)| name.clone())
            .collect();

        for specialized_name in specialized_class_names {
            // IMPORTANT: Skip generating vtables for specialized classes from other modules
            // Extract base class name
            let base_name = if let Some(pos) = specialized_name.find("__mono__") {
                &specialized_name[..pos]
            } else {
                continue; // Not a specialized class, skip
            };

            // Check if this is from a cached generic
            let is_from_cached_generic = self.cached_generics.iter()
                .any(|cached| cached.classes.iter().any(|c| c.name == base_name || {
                    base_name.ends_with(&format!("::{}", c.name))
                }));

            if is_from_cached_generic {
                eprintln!("DEBUG: Skipping vtable generation for '{}' - from cached generic", specialized_name);
                continue;
            }

            let metadata = self.class_metadata.get(&specialized_name)
                .ok_or_else(|| CodegenError::UnsupportedFeature(
                    format!("Class metadata not found for specialized class '{}'", specialized_name)
                ))?
                .clone(); // Clone to avoid borrow issues

            // Create vtable data structure
            let vtable_name = format!("{}_vtable", specialized_name);
            let vtable_size = metadata.virtual_methods.len() * 8; // 8 bytes per function pointer

            // Create a mutable data descriptor for the vtable
            let mut data_desc = DataDescription::new();
            data_desc.define_zeroinit(vtable_size);

            // Declare the vtable data as writable (will be initialized at startup)
            // Use Preemptible linkage for specialized classes (weak linkage equivalent)
            // to avoid duplicate symbol errors when multiple modules use the same specialization
            let linkage = if specialized_name.contains("__mono__") {
                Linkage::Preemptible
            } else {
                Linkage::Export
            };
            let vtable_data_id = self.module.declare_data(
                &vtable_name,
                linkage,
                true,  // writable - will be initialized at runtime
                false, // not thread-local
            ).map_err(CodegenError::ModuleError)?;

            self.module.define_data(vtable_data_id, &data_desc)
                .map_err(CodegenError::ModuleError)?;

            eprintln!("DEBUG: Created vtable '{}' for specialized class with {} entries (linkage: {:?})", vtable_name, metadata.virtual_methods.len(), linkage);

            // Generate an initialization function for this vtable
            self.generate_vtable_init_function(&specialized_name, &metadata)?;
        }

        Ok(())
    }

    fn generate_vtable_init_function(&mut self, class_name: &str, metadata: &ClassMetadata) -> Result<(), CodegenError> {
        // Generate a function like: void ClassName_vtable_init()
        // This function will be called at program startup to initialize the vtable

        let init_func_name = format!("{}_vtable_init", class_name);
        let vtable_name = format!("{}_vtable", class_name);

        // Create function signature: void -> void
        let mut sig = self.module.make_signature();
        sig.call_conv = CallConv::SystemV;
        // No parameters, no return value

        // Declare the initialization function
        // Use Preemptible linkage for specialized classes (weak linkage equivalent)
        let linkage = if class_name.contains("__mono__") {
            Linkage::Preemptible
        } else {
            Linkage::Export
        };
        let init_func_id = self.module.declare_function(&init_func_name, linkage, &sig)
            .map_err(CodegenError::ModuleError)?;

        // Store for later use
        self.functions.insert(init_func_name.clone(), init_func_id);

        // Generate the function body
        self.context.func.signature = sig;
        let mut func_ctx = FunctionBuilderContext::new();
        let mut builder = FunctionBuilder::new(&mut self.context.func, &mut func_ctx);

        let entry_block = builder.create_block();
        builder.switch_to_block(entry_block);
        builder.seal_block(entry_block);

        // Get the address of the vtable data
        let vtable_data_id = self.module.declare_data(
            &vtable_name,
            Linkage::Export,
            true,
            false,
        ).map_err(CodegenError::ModuleError)?;

        let vtable_ref = self.module.declare_data_in_func(vtable_data_id, &mut builder.func);
        let vtable_addr = builder.ins().global_value(I64, vtable_ref);

        // For each virtual method, store its function pointer in the vtable
        for (i, vmethod) in metadata.virtual_methods.iter().enumerate() {
            let method_name = format!("{}__{}", class_name, vmethod.name);

            // Get the function ID for this method
            if let Some(&func_id) = self.functions.get(&method_name) {
                // Get function reference
                let func_ref = self.module.declare_func_in_func(func_id, &mut builder.func);

                // Get function address as a pointer
                let func_addr = builder.ins().func_addr(I64, func_ref);

                // Calculate offset in vtable (i * 8 bytes)
                let offset = (i * 8) as i32;

                // Store function pointer at vtable[i]
                builder.ins().store(MemFlags::new(), func_addr, vtable_addr, offset);
            }
        }

        // Return from init function
        builder.ins().return_(&[]);
        builder.finalize();

        // Define the function
        self.module.define_function(init_func_id, &mut self.context)
            .map_err(CodegenError::ModuleError)?;

        self.module.clear_context(&mut self.context);

        eprintln!("DEBUG: Generated vtable init function '{}'", init_func_name);
        Ok(())
    }

    /// Resolve a class name to its canonical form by trying multiple lookups
    /// Handles qualified names like "collections::Int64Stack" -> "std::collections::Int64Stack"
    fn resolve_class_name<'a>(class_metadata: &'a HashMap<String, ClassMetadata>, class_name: &str) -> Option<&'a String> {
        // Try exact match first
        if class_metadata.contains_key(class_name) {
            return Some(class_name).map(|s| class_metadata.get_key_value(s).unwrap().0);
        }

        // If it contains "::", extract the last component and look for matches
        if class_name.contains("::") {
            let last_component = class_name.split("::").last().unwrap_or(class_name);

            // Look for any key that matches the last component or ends with the full qualified name
            for key in class_metadata.keys() {
                // First, check if the key ends with the full qualified name (e.g., "std::collections::Int64Stack" ends with "collections::Int64Stack")
                if key.ends_with(class_name) {
                    return Some(key);
                }
                // Second, check if the key exactly matches the last component (e.g., "Int64Stack")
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
    fn needs_finalizer(class_name: &str) -> bool {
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
    fn get_finalizer_name(class_name: &str) -> String {
        let base_name = class_name.split("::").last().unwrap_or(class_name);
        format!("plat_finalize_{}", base_name.to_lowercase())
    }

    #[allow(dead_code)]
    fn get_field_info(&self, class_name: &str, field_name: &str) -> Result<(i32, Type), CodegenError> {
        Self::get_field_info_static(&self.class_metadata, class_name, field_name)
    }

    #[allow(dead_code)]
    fn get_field_info_static(class_metadata: &HashMap<String, ClassMetadata>, class_name: &str, field_name: &str) -> Result<(i32, Type), CodegenError> {
        let metadata = class_metadata.get(class_name)
            .ok_or_else(|| CodegenError::UnsupportedFeature(
                format!("Unknown class '{}'", class_name)
            ))?;

        let field = metadata.fields.iter()
            .find(|f| f.name == field_name)
            .ok_or_else(|| CodegenError::UnsupportedFeature(
                format!("Unknown field '{}' in class '{}'", field_name, class_name)
            ))?;

        Ok((field.offset, field.cranelift_type))
    }

    #[allow(dead_code)]
    fn get_class_size(&self, class_name: &str) -> Result<i32, CodegenError> {
        let metadata = self.class_metadata.get(class_name)
            .ok_or_else(|| CodegenError::UnsupportedFeature(
                format!("Unknown class '{}'", class_name)
            ))?;

        Ok(metadata.size)
    }

    pub fn generate_code(mut self, program: &Program) -> Result<Vec<u8>, CodegenError> {
        // Extract module name for function name mangling
        if let Some(mod_decl) = &program.module_decl {
            self.module_name = Some(mod_decl.path.join("::"));
        }

        // Process type aliases
        for type_alias in &program.type_aliases {
            self.type_aliases.insert(type_alias.name.clone(), type_alias.ty.clone());
        }

        // Process newtypes - they map to their underlying type at runtime
        for newtype in &program.newtypes {
            self.newtypes.insert(newtype.name.clone(), newtype.underlying_type.clone());
        }

        // Build class metadata first (before declaring functions)
        for class_decl in &program.classes {
            eprintln!("DEBUG: Building metadata for class: {}", class_decl.name);
            self.build_class_metadata(class_decl)?;

            // Also store with qualified name if in a module
            if let Some(ref module_name) = self.module_name {
                let qualified_name = format!("{}::{}", module_name, class_decl.name);
                if !self.class_metadata.contains_key(&qualified_name) {
                    if let Some(metadata) = self.class_metadata.get(&class_decl.name) {
                        self.class_metadata.insert(qualified_name.clone(), metadata.clone());
                        eprintln!("DEBUG: Also stored class metadata for '{}'", qualified_name);
                    }
                }
            }
        }
        eprintln!("DEBUG: Built metadata for {} classes", self.class_metadata.len());

        // Build metadata for specialized generic classes
        self.build_specialized_class_metadata(program)?;

        // First pass: declare all functions (including enum methods and test functions)
        for function in &program.functions {
            self.declare_function(function)?;
        }

        // Declare enum methods
        for enum_decl in &program.enums {
            for method in &enum_decl.methods {
                let method_name = format!("{}::{}", enum_decl.name, method.name);
                self.method_names.insert(method_name.clone()); // Track as method (needs implicit self)
                self.declare_function_with_name(&method_name, method)?;
            }
        }

        // Declare class methods
        for class_decl in &program.classes {
            for method in &class_decl.methods {
                let method_name = format!("{}__{}", class_decl.name, method.name);
                // Track as method (needs implicit self) - but not for static methods
                // Init methods DO receive self as a parameter (allocated instance to initialize)
                if !method.is_static {
                    self.method_names.insert(method_name.clone());
                }
                self.declare_function_with_name(&method_name, method)?;
            }
        }

        // Declare test functions (only in test mode)
        if self.test_mode {
            for test_block in &program.test_blocks {
                for function in &test_block.functions {
                    self.declare_function(function)?;
                }
            }
        }

        // Declare bench functions (only in bench mode)
        if self.bench_mode {
            for bench_block in &program.bench_blocks {
                for function in &bench_block.functions {
                    self.declare_function(function)?;
                }
            }
        }

        // Generate specialized versions of generic functions BEFORE generating function bodies
        // (so that calls to specialized functions can be resolved)
        self.generate_specialized_functions(program)?;

        // Generate specialized versions of generic class methods BEFORE generating function bodies
        // Clone all programs to avoid borrow checker issues
        let all_programs_copy = self.all_programs.clone();
        let all_programs_refs: Vec<&Program> = all_programs_copy.iter().collect();
        self.generate_specialized_class_methods(program, &all_programs_refs)?;

        // Generate vtables for classes with virtual methods
        self.generate_vtables(program)?;

        // Second pass: generate code for all functions
        for function in &program.functions {
            self.generate_function(function)?;
        }

        // Generate code for enum methods
        for enum_decl in &program.enums {
            for method in &enum_decl.methods {
                let method_name = format!("{}::{}", enum_decl.name, method.name);
                self.generate_function_with_name(&method_name, method)?;
            }
        }

        // Generate code for class methods
        for class_decl in &program.classes {
            for method in &class_decl.methods {
                let method_name = format!("{}__{}", class_decl.name, method.name);
                self.generate_function_with_name(&method_name, method)?;
            }
        }

        // Generate code for test functions (only in test mode)
        if self.test_mode {
            for test_block in &program.test_blocks {
                for function in &test_block.functions {
                    self.generate_function(function)?;
                }
            }
        }

        // Generate code for bench functions (only in bench mode)
        if self.bench_mode {
            for bench_block in &program.bench_blocks {
                for function in &bench_block.functions {
                    self.generate_function(function)?;
                }
            }
        }

        // Finalize the module and return object code
        let object_product = self.module.finish();
        Ok(object_product.emit().map_err(CodegenError::ObjectEmitError)?)
    }

    fn declare_function(&mut self, function: &ast::Function) -> Result<(), CodegenError> {
        let mangled_name = self.mangle_function_name(&function.name);
        self.declare_function_with_name(&mangled_name, function)
    }

    fn declare_function_with_name(&mut self, name: &str, function: &ast::Function) -> Result<(), CodegenError> {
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

    fn generate_function(&mut self, function: &ast::Function) -> Result<(), CodegenError> {
        let mangled_name = self.mangle_function_name(&function.name);
        self.generate_function_with_name(&mangled_name, function)
    }

    fn generate_function_with_name(&mut self, name: &str, function: &ast::Function) -> Result<(), CodegenError> {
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

    /// Generate specialized versions of generic functions based on type instantiations
    fn generate_specialized_functions(&mut self, program: &Program) -> Result<(), CodegenError> {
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
    fn generate_specialized_class_methods(&mut self, program: &Program, all_programs: &[&Program]) -> Result<(), CodegenError> {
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
    fn extract_type_args_from_specialized_name(&self, specialized_name: &str, type_params: &[String]) -> Result<Vec<HirType>, CodegenError> {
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
    fn string_to_hir_type(&self, s: &str) -> Result<HirType, CodegenError> {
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
    fn mangle_generic_name(base_name: &str, type_args: &[HirType]) -> String {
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
    fn mangle_hir_type(ty: &HirType) -> String {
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
    fn unmangle_hir_type(mangled: &str) -> HirType {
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
    fn parse_type_args(s: &str) -> Vec<HirType> {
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
    fn hir_type_to_ast_type(hir_ty: &HirType) -> AstType {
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
    fn ast_type_to_hir_type_simple(ast_ty: &AstType) -> HirType {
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
    fn substitute_type_in_ast(ast_ty: &AstType, type_subst: &HashMap<String, HirType>) -> AstType {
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
    fn substitute_types_in_expression(expr: &Expression, type_subst: &HashMap<String, HirType>) -> Expression {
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
    fn substitute_types_in_statement(stmt: &Statement, type_subst: &HashMap<String, HirType>) -> Statement {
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
    fn specialize_function_ast(&self, func: &ast::Function, type_subst: &HashMap<String, HirType>) -> Result<ast::Function, CodegenError> {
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
            span: func.span.clone(),
        })
    }

    fn generate_statement_helper(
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

    fn generate_range_for_loop(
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

    fn generate_expression_with_expected_type(
        builder: &mut FunctionBuilder,
        expr: &Expression,
        expected_type: Option<&AstType>,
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
        match expr {
            Expression::Literal(Literal::Array(elements, _)) => {
                // Use expected type information for array generation
                Self::generate_typed_array_literal(builder, elements, expected_type, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)
            }
            Expression::Literal(Literal::Dict(pairs, _)) => {
                // Use expected type information for dict generation
                Self::generate_typed_dict_literal(builder, pairs, expected_type, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)
            }
            Expression::Literal(Literal::Set(elements, _)) => {
                // Use expected type information for set generation
                Self::generate_typed_set_literal(builder, elements, expected_type, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)
            }
            Expression::ConstructorCall { class_name, args, span } => {
                // For constructor calls, use the expected type to determine the specialized class name
                Self::generate_typed_constructor_call(builder, class_name, args, span, expected_type, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)
            }
            _ => {
                // For non-array expressions, use the regular helper
                Self::generate_expression_helper(builder, expr, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)
            }
        }
    }

    fn generate_typed_dict_literal(
        builder: &mut FunctionBuilder,
        pairs: &[(Expression, Expression)],
        expected_type: Option<&AstType>,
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
        if pairs.is_empty() {
            // For empty dicts, determine type from annotation or default to string->i32
            let default_key = AstType::String(Span::new(0, 0));
            let default_val = AstType::Int32(Span::new(0, 0));
            let (_key_type, _value_type) = if let Some(AstType::Dict(key_type, value_type, _)) = expected_type {
                (key_type.as_ref(), value_type.as_ref())
            } else {
                (&default_key, &default_val) // default
            };

            // Create empty dict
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

            // Determine value type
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

        let count = pairs.len() as i64;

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

    fn generate_typed_set_literal(
        builder: &mut FunctionBuilder,
        elements: &[Expression],
        expected_type: Option<&AstType>,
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
        if elements.is_empty() {
            // For empty sets, determine type from annotation or default to i32
            let default_elem = AstType::Int32(Span::new(0, 0));
            let _element_type = if let Some(AstType::Set(element_type, _)) = expected_type {
                element_type.as_ref()
            } else {
                &default_elem // default
            };

            // Create empty set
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

        let count = elements.len() as i64;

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

    fn generate_typed_constructor_call(
        builder: &mut FunctionBuilder,
        class_name: &str,
        args: &[NamedArg],
        _span: &Span,
        expected_type: Option<&AstType>,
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
        // Determine the actual class name to use based on expected type
        // If expected type is a generic class with type arguments, use the specialized name
        let actual_class_name = if let Some(AstType::Named(type_name, type_args, _)) = expected_type {
            if !type_args.is_empty() {
                // Convert AST type arguments to HirType
                let hir_type_args: Vec<HirType> = type_args.iter()
                    .map(|ast_ty| Self::ast_type_to_hir_type_simple(ast_ty))
                    .collect();

                // Generate the specialized name
                let specialized = Self::mangle_generic_name(type_name, &hir_type_args);
                eprintln!("DEBUG generate_typed_constructor_call: Using specialized name '{}' for constructor of '{}'", specialized, class_name);
                specialized
            } else {
                class_name.to_string()
            }
        } else {
            class_name.to_string()
        };

        // Resolve the class name (handles qualified names like collections::Int64Stack)
        let resolved_class_name = Self::resolve_class_name(class_metadata, &actual_class_name)
            .unwrap_or(&actual_class_name);

        // Call the init method to create and initialize the instance
        // Construct the mangled init method name
        let init_method_name = format!("{}__init", resolved_class_name);

        // Check if the init function exists in the functions map
        let init_func_id = if let Some(&func_id) = functions.get(&init_method_name) {
            func_id
        } else {
            // Declare the init function dynamically
            // Look up init method signature from symbol table if available
            if let Some(st) = symbol_table {
                if let Some(plat_hir::Symbol::Class(class_info)) = st.global_symbols.get(resolved_class_name) {
                    if let Some(init_sig) = class_info.methods.get("init") {
                        // Create the function signature for the init method
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;

                        // Add implicit self parameter for init method (class methods always have self)
                        sig.params.push(AbiParam::new(I64));

                        // Add parameters from init signature
                        for (_param_name, param_type) in &init_sig.params {
                            let cranelift_type = Self::hir_type_to_cranelift(param_type);
                            sig.params.push(AbiParam::new(cranelift_type));
                        }

                        // Init methods return a pointer to the class instance
                        sig.returns.push(AbiParam::new(I64));

                        // Declare the init function
                        let func_id = module.declare_function(&init_method_name, Linkage::Import, &sig)
                            .map_err(CodegenError::ModuleError)?;
                        func_id
                    } else {
                        return Err(CodegenError::UnsupportedFeature(
                            format!("Class '{}' has no init method", resolved_class_name)
                        ));
                    }
                } else {
                    return Err(CodegenError::UnsupportedFeature(
                        format!("Unknown class '{}' in constructor", resolved_class_name)
                    ));
                }
            } else {
                return Err(CodegenError::UnsupportedFeature(
                    "Symbol table not available for constructor call".to_string()
                ));
            }
        };

        // Get function reference in current function
        let init_func_ref = module.declare_func_in_func(init_func_id, builder.func);

        // Allocate the class instance first
        // Look up class metadata to get the size
        let class_size = if let Some(metadata) = class_metadata.get(resolved_class_name) {
            metadata.size as i64
        } else {
            return Err(CodegenError::UnsupportedFeature(
                format!("No metadata found for class '{}'", resolved_class_name)
            ));
        };

        // Declare plat_gc_alloc function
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

        // Allocate memory
        let size_val = builder.ins().iconst(I64, class_size);
        let alloc_call = builder.ins().call(gc_alloc_ref, &[size_val]);
        let class_ptr = builder.inst_results(alloc_call)[0];

        // Generate argument values in the order they appear in args
        let mut arg_values = Vec::new();
        // First argument is the allocated instance (self)
        arg_values.push(class_ptr);

        // Then add user-provided arguments
        for arg in args {
            let arg_val = Self::generate_expression_helper(
                builder, &arg.value, variables, variable_types, functions, module,
                string_counter, variable_counter, class_metadata, test_mode,
                symbol_table, call_site_type_args, current_specialized_context,
                type_aliases, function_name, function_return_type
            )?;
            arg_values.push(arg_val);
        }

        // Call the init function with (self, user_args...)
        let call = builder.ins().call(init_func_ref, &arg_values);
        let _result = builder.inst_results(call)[0]; // Init returns self, but we already have class_ptr

        eprintln!("DEBUG typed_constructor: Calling init method '{}' for class '{}'",
                 init_method_name, resolved_class_name);

        // Return the initialized class instance
        Ok(class_ptr)
    }

    fn generate_expression_helper(
        builder: &mut FunctionBuilder,
        expr: &Expression,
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
        match expr {
            Expression::Literal(literal) => {
                Self::generate_literal(builder, literal, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)
            }
            Expression::Identifier { name, .. } => {
                if let Some(&var) = variables.get(name) {
                    Ok(builder.use_var(var))
                } else {
                    Err(CodegenError::UndefinedVariable(name.clone()))
                }
            }
            Expression::Binary { left, op, op_span: _, right, .. } => {
                match op {
                    // For non-short-circuit operators, evaluate both operands first
                    BinaryOp::Add | BinaryOp::Subtract | BinaryOp::Multiply |
                    BinaryOp::Divide | BinaryOp::Modulo | BinaryOp::Equal |
                    BinaryOp::NotEqual | BinaryOp::Less | BinaryOp::LessEqual |
                    BinaryOp::Greater | BinaryOp::GreaterEqual => {
                        let left_val = Self::generate_expression_helper(builder, left, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let right_val = Self::generate_expression_helper(builder, right, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        // Determine if we're working with floats or strings
                        let left_type = Self::infer_expression_type(left, variable_types);
                        let is_float = matches!(left_type, VariableType::Float8 | VariableType::Float16 | VariableType::Float32 | VariableType::Float64);
                        let is_string = matches!(left_type, VariableType::String);

                        match op {
                            BinaryOp::Add => {
                                if is_string {
                                    // String concatenation
                                    let func_sig = {
                                        let mut sig = module.make_signature();
                                        sig.call_conv = CallConv::SystemV;
                                        sig.params.push(AbiParam::new(I64)); // string1 pointer
                                        sig.params.push(AbiParam::new(I64)); // string2 pointer
                                        sig.returns.push(AbiParam::new(I64)); // result string pointer
                                        sig
                                    };

                                    let func_id = module.declare_function("plat_string_concat", Linkage::Import, &func_sig)
                                        .map_err(CodegenError::ModuleError)?;
                                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                                    let call = builder.ins().call(func_ref, &[left_val, right_val]);
                                    Ok(builder.inst_results(call)[0])
                                } else if is_float {
                                    Ok(builder.ins().fadd(left_val, right_val))
                                } else {
                                    Ok(builder.ins().iadd(left_val, right_val))
                                }
                            }
                            BinaryOp::Subtract => {
                                if is_float {
                                    Ok(builder.ins().fsub(left_val, right_val))
                                } else {
                                    Ok(builder.ins().isub(left_val, right_val))
                                }
                            }
                            BinaryOp::Multiply => {
                                if is_float {
                                    Ok(builder.ins().fmul(left_val, right_val))
                                } else {
                                    Ok(builder.ins().imul(left_val, right_val))
                                }
                            }
                            BinaryOp::Divide => {
                                if is_float {
                                    Ok(builder.ins().fdiv(left_val, right_val))
                                } else {
                                    Ok(builder.ins().sdiv(left_val, right_val))
                                }
                            }
                            BinaryOp::Modulo => Ok(builder.ins().srem(left_val, right_val)),
                            BinaryOp::Equal => {
                                if is_string {
                                    // String equality comparison
                                    let func_sig = {
                                        let mut sig = module.make_signature();
                                        sig.call_conv = CallConv::SystemV;
                                        sig.params.push(AbiParam::new(I64)); // string1 pointer
                                        sig.params.push(AbiParam::new(I64)); // string2 pointer
                                        sig.returns.push(AbiParam::new(I32)); // bool result
                                        sig
                                    };

                                    let func_id = module.declare_function("plat_string_equals", Linkage::Import, &func_sig)
                                        .map_err(CodegenError::ModuleError)?;
                                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                                    let call = builder.ins().call(func_ref, &[left_val, right_val]);
                                    Ok(builder.inst_results(call)[0])
                                } else if is_float {
                                    let cmp = builder.ins().fcmp(FloatCC::Equal, left_val, right_val);
                                    Ok(builder.ins().uextend(I32, cmp))
                                } else {
                                    let cmp = builder.ins().icmp(IntCC::Equal, left_val, right_val);
                                    Ok(builder.ins().uextend(I32, cmp))
                                }
                            }
                            BinaryOp::NotEqual => {
                                if is_string {
                                    // String inequality comparison
                                    let func_sig = {
                                        let mut sig = module.make_signature();
                                        sig.call_conv = CallConv::SystemV;
                                        sig.params.push(AbiParam::new(I64)); // string1 pointer
                                        sig.params.push(AbiParam::new(I64)); // string2 pointer
                                        sig.returns.push(AbiParam::new(I32)); // bool result
                                        sig
                                    };

                                    let func_id = module.declare_function("plat_string_equals", Linkage::Import, &func_sig)
                                        .map_err(CodegenError::ModuleError)?;
                                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                                    let call = builder.ins().call(func_ref, &[left_val, right_val]);
                                    let equals_result = builder.inst_results(call)[0];
                                    // Invert the result for not-equal
                                    let zero = builder.ins().iconst(I32, 0);
                                    let not_equal = builder.ins().icmp(IntCC::Equal, equals_result, zero);
                                    Ok(builder.ins().uextend(I32, not_equal))
                                } else if is_float {
                                    let cmp = builder.ins().fcmp(FloatCC::NotEqual, left_val, right_val);
                                    Ok(builder.ins().uextend(I32, cmp))
                                } else {
                                    let cmp = builder.ins().icmp(IntCC::NotEqual, left_val, right_val);
                                    Ok(builder.ins().uextend(I32, cmp))
                                }
                            }
                            BinaryOp::Less => {
                                if is_float {
                                    let cmp = builder.ins().fcmp(FloatCC::LessThan, left_val, right_val);
                                    Ok(builder.ins().uextend(I32, cmp))
                                } else {
                                    let cmp = builder.ins().icmp(IntCC::SignedLessThan, left_val, right_val);
                                    Ok(builder.ins().uextend(I32, cmp))
                                }
                            }
                            BinaryOp::LessEqual => {
                                if is_float {
                                    let cmp = builder.ins().fcmp(FloatCC::LessThanOrEqual, left_val, right_val);
                                    Ok(builder.ins().uextend(I32, cmp))
                                } else {
                                    let cmp = builder.ins().icmp(IntCC::SignedLessThanOrEqual, left_val, right_val);
                                    Ok(builder.ins().uextend(I32, cmp))
                                }
                            }
                            BinaryOp::Greater => {
                                if is_float {
                                    let cmp = builder.ins().fcmp(FloatCC::GreaterThan, left_val, right_val);
                                    Ok(builder.ins().uextend(I32, cmp))
                                } else {
                                    let cmp = builder.ins().icmp(IntCC::SignedGreaterThan, left_val, right_val);
                                    Ok(builder.ins().uextend(I32, cmp))
                                }
                            }
                            BinaryOp::GreaterEqual => {
                                if is_float {
                                    let cmp = builder.ins().fcmp(FloatCC::GreaterThanOrEqual, left_val, right_val);
                                    Ok(builder.ins().uextend(I32, cmp))
                                } else {
                                    let cmp = builder.ins().icmp(IntCC::SignedGreaterThanOrEqual, left_val, right_val);
                                    Ok(builder.ins().uextend(I32, cmp))
                                }
                            }
                            _ => unreachable!()
                        }
                    }
                    BinaryOp::And => {
                        // Short-circuit AND: evaluate left first
                        let left_val = Self::generate_expression_helper(builder, left, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        // If left is false, don't evaluate right
                        let zero = builder.ins().iconst(I32, 0);
                        let left_is_true = builder.ins().icmp_imm(IntCC::NotEqual, left_val, 0);

                        // Create blocks for short-circuit evaluation
                        let eval_right_block = builder.create_block();
                        let merge_block = builder.create_block();

                        // Add block parameter to merge block to receive the result
                        builder.append_block_param(merge_block, I32);
                        *variable_counter += 1; // Increment to avoid value number collisions

                        // If left is true, evaluate right; otherwise, short-circuit to false
                        builder.ins().brif(left_is_true, eval_right_block, &[], merge_block, &[zero]);

                        // Evaluate right expression
                        builder.switch_to_block(eval_right_block);
                        builder.seal_block(eval_right_block);

                        // Now evaluate the right operand
                        let right_val = Self::generate_expression_helper(builder, right, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let right_is_true = builder.ins().icmp_imm(IntCC::NotEqual, right_val, 0);
                        let right_as_i32 = builder.ins().uextend(I32, right_is_true);
                        builder.ins().jump(merge_block, &[right_as_i32]);

                        // Merge block contains the final result
                        builder.switch_to_block(merge_block);
                        builder.seal_block(merge_block);

                        Ok(builder.block_params(merge_block)[0])
                    }
                    BinaryOp::Or => {
                        // Short-circuit OR: evaluate left first
                        let left_val = Self::generate_expression_helper(builder, left, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        // If left is true, don't evaluate right
                        let one = builder.ins().iconst(I32, 1);
                        let left_is_false = builder.ins().icmp_imm(IntCC::Equal, left_val, 0);

                        // Create blocks for short-circuit evaluation
                        let eval_right_block = builder.create_block();
                        let merge_block = builder.create_block();

                        // Add block parameter to merge block to receive the result
                        builder.append_block_param(merge_block, I32);
                        *variable_counter += 1; // Increment to avoid value number collisions

                        // If left is false, evaluate right; otherwise, short-circuit to true
                        builder.ins().brif(left_is_false, eval_right_block, &[], merge_block, &[one]);

                        // Evaluate right expression
                        builder.switch_to_block(eval_right_block);
                        builder.seal_block(eval_right_block);

                        // Now evaluate the right operand
                        let right_val = Self::generate_expression_helper(builder, right, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let right_is_true = builder.ins().icmp_imm(IntCC::NotEqual, right_val, 0);
                        let right_as_i32 = builder.ins().uextend(I32, right_is_true);
                        builder.ins().jump(merge_block, &[right_as_i32]);

                        // Merge block contains the final result
                        builder.switch_to_block(merge_block);
                        builder.seal_block(merge_block);

                        Ok(builder.block_params(merge_block)[0])
                    }
                }
            }
            Expression::Unary { op, op_span: _, operand, .. } => {
                let operand_val = Self::generate_expression_helper(builder, operand, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                match op {
                    UnaryOp::Negate => {
                        // Check if operand is a float type - use fneg for floats, ineg for integers
                        let operand_type = builder.func.dfg.value_type(operand_val);
                        if operand_type == F32 || operand_type == F64 {
                            Ok(builder.ins().fneg(operand_val))
                        } else {
                            Ok(builder.ins().ineg(operand_val))
                        }
                    }
                    UnaryOp::Not => {
                        // Convert to boolean (0 = false, non-zero = true), then flip
                        let zero = builder.ins().iconst(I32, 0);
                        let is_zero = builder.ins().icmp(IntCC::Equal, operand_val, zero);
                        Ok(builder.ins().uextend(I32, is_zero))
                    }
                }
            }
            Expression::Assignment { target, value, .. } => {
                let val = Self::generate_expression_helper(builder, value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                match target.as_ref() {
                    Expression::Identifier { name, .. } => {
                        if let Some(&var) = variables.get(name) {
                            builder.def_var(var, val);
                            Ok(val)
                        } else {
                            Err(CodegenError::UndefinedVariable(name.clone()))
                        }
                    }
                    Expression::MemberAccess { object, member, .. } => {
                        // For member access assignment to class fields
                        // We need to:
                        // 1. Get the object pointer (should be in a variable)
                        // 2. Calculate the field offset
                        // 3. Store the value at object_ptr + offset

                        // Get the object value (class instance pointer)
                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        // Determine class name from the object type
                        let class_name = Self::get_class_name(object, variable_types)
                            .ok_or_else(|| CodegenError::UnsupportedFeature(
                                format!("Cannot determine class type for member access assignment")
                            ))?;

                        // Look up field offset from class metadata
                        let (offset, _field_type) = Self::get_field_info_static(class_metadata, &class_name, member)?;

                        // Store the value at the computed offset
                        builder.ins().store(MemFlags::new(), val, object_val, offset);

                        Ok(val)
                    }
                    _ => {
                        Err(CodegenError::UnsupportedFeature(
                            "Invalid assignment target in codegen".to_string()
                        ))
                    }
                }
            }
            Expression::Call { function, args, span, .. } => {
                // Handle built-in assert function
                if function == "assert" {
                    // Find the 'condition' and optional 'message' arguments
                    let condition_arg = args.iter()
                        .find(|arg| arg.name == "condition")
                        .ok_or_else(|| CodegenError::AssertError("Missing 'condition' argument in assert".to_string()))?;

                    let message_arg = args.iter().find(|arg| arg.name == "message");

                    // Generate code for the condition
                    let condition_val = Self::generate_expression_helper(
                        builder, &condition_arg.value, variables, variable_types,
                        functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type
            )?;

                    // Generate code for the optional message
                    let message_val = if let Some(msg_arg) = message_arg {
                        Self::generate_expression_helper(
                            builder, &msg_arg.value, variables, variable_types,
                            functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type
            )?
                    } else {
                        // Use null pointer for default message
                        builder.ins().iconst(I64, 0)
                    };

                    // In test mode, use plat_assert_test which returns Bool
                    // In normal mode, use plat_assert which exits on failure
                    if test_mode {
                        // Declare plat_assert_test function (returns bool)
                        let assert_sig = {
                            let mut sig = module.make_signature();
                            sig.call_conv = CallConv::SystemV;
                            sig.params.push(AbiParam::new(I32)); // condition (bool as i32)
                            sig.params.push(AbiParam::new(I64)); // message pointer
                            sig.returns.push(AbiParam::new(I32)); // returns bool
                            sig
                        };

                        let assert_id = module.declare_function("plat_assert_test", Linkage::Import, &assert_sig)
                            .map_err(CodegenError::ModuleError)?;
                        let assert_ref = module.declare_func_in_func(assert_id, builder.func);

                        // Call plat_assert_test and return the result
                        let call = builder.ins().call(assert_ref, &[condition_val, message_val]);
                        let result = builder.inst_results(call)[0];
                        return Ok(result);
                    } else {
                        // Declare plat_assert function (void return)
                        let assert_sig = {
                            let mut sig = module.make_signature();
                            sig.call_conv = CallConv::SystemV;
                            sig.params.push(AbiParam::new(I32)); // condition (bool as i32)
                            sig.params.push(AbiParam::new(I64)); // message pointer
                            sig
                        };

                        let assert_id = module.declare_function("plat_assert", Linkage::Import, &assert_sig)
                            .map_err(CodegenError::ModuleError)?;
                        let assert_ref = module.declare_func_in_func(assert_id, builder.func);

                        // Call plat_assert
                        builder.ins().call(assert_ref, &[condition_val, message_val]);

                        // assert returns Unit, represented as 0
                        return Ok(builder.ins().iconst(I64, 0));
                    }
                }

                // Handle built-in __test_reset function (test mode only)
                if function == "__test_reset" {
                    // Declare plat_test_reset function
                    let reset_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig
                    };

                    let reset_id = module.declare_function("plat_test_reset", Linkage::Import, &reset_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let reset_ref = module.declare_func_in_func(reset_id, builder.func);

                    // Call plat_test_reset
                    builder.ins().call(reset_ref, &[]);

                    // __test_reset returns Unit, represented as 0
                    return Ok(builder.ins().iconst(I64, 0));
                }

                // Handle built-in __test_check function (test mode only)
                if function == "__test_check" {
                    // Declare plat_test_check function
                    let check_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.returns.push(AbiParam::new(I32)); // returns bool
                        sig
                    };

                    let check_id = module.declare_function("plat_test_check", Linkage::Import, &check_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let check_ref = module.declare_func_in_func(check_id, builder.func);

                    // Call plat_test_check and return the result
                    let call = builder.ins().call(check_ref, &[]);
                    let result = builder.inst_results(call)[0];
                    return Ok(result);
                }

                // Handle built-in tcp_listen function
                if function == "tcp_listen" {
                    // tcp_listen(host: String, port: Int32) -> Result<Int32, String>
                    let host_arg = args.iter().find(|arg| arg.name == "host")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("tcp_listen missing 'host' parameter".to_string()))?;
                    let port_arg = args.iter().find(|arg| arg.name == "port")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("tcp_listen missing 'port' parameter".to_string()))?;

                    let host_val = Self::generate_expression_helper(builder, &host_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let port_val = Self::generate_expression_helper(builder, &port_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // host (string pointer)
                        sig.params.push(AbiParam::new(I32)); // port
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_tcp_listen", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[host_val, port_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in tcp_accept function
                if function == "tcp_accept" {
                    // tcp_accept(listener: Int32) -> Result<Int32, String>
                    let listener_arg = args.iter().find(|arg| arg.name == "listener")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("tcp_accept missing 'listener' parameter".to_string()))?;

                    let listener_val = Self::generate_expression_helper(builder, &listener_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32)); // listener fd
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_tcp_accept", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[listener_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in tcp_connect function
                if function == "tcp_connect" {
                    // tcp_connect(host: String, port: Int32) -> Result<Int32, String>
                    let host_arg = args.iter().find(|arg| arg.name == "host")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("tcp_connect missing 'host' parameter".to_string()))?;
                    let port_arg = args.iter().find(|arg| arg.name == "port")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("tcp_connect missing 'port' parameter".to_string()))?;

                    let host_val = Self::generate_expression_helper(builder, &host_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let port_val = Self::generate_expression_helper(builder, &port_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // host (string pointer)
                        sig.params.push(AbiParam::new(I32)); // port
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_tcp_connect", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[host_val, port_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in tcp_read function
                if function == "tcp_read" {
                    // tcp_read(socket: Int32, max_bytes: Int32) -> Result<String, String>
                    let socket_arg = args.iter().find(|arg| arg.name == "socket")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("tcp_read missing 'socket' parameter".to_string()))?;
                    let max_bytes_arg = args.iter().find(|arg| arg.name == "max_bytes")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("tcp_read missing 'max_bytes' parameter".to_string()))?;

                    let socket_val = Self::generate_expression_helper(builder, &socket_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let max_bytes_val = Self::generate_expression_helper(builder, &max_bytes_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32)); // socket fd
                        sig.params.push(AbiParam::new(I32)); // max_bytes
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_tcp_read", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[socket_val, max_bytes_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in tcp_write function
                if function == "tcp_write" {
                    // tcp_write(socket: Int32, data: String) -> Result<Int32, String>
                    let socket_arg = args.iter().find(|arg| arg.name == "socket")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("tcp_write missing 'socket' parameter".to_string()))?;
                    let data_arg = args.iter().find(|arg| arg.name == "data")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("tcp_write missing 'data' parameter".to_string()))?;

                    let socket_val = Self::generate_expression_helper(builder, &socket_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let data_val = Self::generate_expression_helper(builder, &data_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32)); // socket fd
                        sig.params.push(AbiParam::new(I64)); // data (string pointer)
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_tcp_write", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[socket_val, data_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in tcp_close function
                if function == "tcp_close" {
                    // tcp_close(socket: Int32) -> Result<Bool, String>
                    let socket_arg = args.iter().find(|arg| arg.name == "socket")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("tcp_close missing 'socket' parameter".to_string()))?;

                    let socket_val = Self::generate_expression_helper(builder, &socket_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32)); // socket fd
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_tcp_close", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[socket_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in file_open function
                if function == "file_open" {
                    // file_open(path: String, mode: String) -> Result<Int32, String>
                    let path_arg = args.iter().find(|arg| arg.name == "path")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_open missing 'path' parameter".to_string()))?;
                    let mode_arg = args.iter().find(|arg| arg.name == "mode")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_open missing 'mode' parameter".to_string()))?;

                    let path_val = Self::generate_expression_helper(builder, &path_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let mode_val = Self::generate_expression_helper(builder, &mode_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // path string pointer
                        sig.params.push(AbiParam::new(I64)); // mode string pointer
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_file_open", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[path_val, mode_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in file_read function
                if function == "file_read" {
                    // file_read(fd: Int32, max_bytes: Int32) -> Result<String, String>
                    let fd_arg = args.iter().find(|arg| arg.name == "fd")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_read missing 'fd' parameter".to_string()))?;
                    let max_bytes_arg = args.iter().find(|arg| arg.name == "max_bytes")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_read missing 'max_bytes' parameter".to_string()))?;

                    let fd_val = Self::generate_expression_helper(builder, &fd_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let max_bytes_val = Self::generate_expression_helper(builder, &max_bytes_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32)); // fd
                        sig.params.push(AbiParam::new(I32)); // max_bytes
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_file_read", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[fd_val, max_bytes_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in file_write function
                if function == "file_write" {
                    // file_write(fd: Int32, data: String) -> Result<Int32, String>
                    let fd_arg = args.iter().find(|arg| arg.name == "fd")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_write missing 'fd' parameter".to_string()))?;
                    let data_arg = args.iter().find(|arg| arg.name == "data")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_write missing 'data' parameter".to_string()))?;

                    let fd_val = Self::generate_expression_helper(builder, &fd_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let data_val = Self::generate_expression_helper(builder, &data_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32)); // fd
                        sig.params.push(AbiParam::new(I64)); // data string pointer
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_file_write", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[fd_val, data_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in file_close function
                if function == "file_close" {
                    // file_close(fd: Int32) -> Result<Bool, String>
                    let fd_arg = args.iter().find(|arg| arg.name == "fd")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_close missing 'fd' parameter".to_string()))?;

                    let fd_val = Self::generate_expression_helper(builder, &fd_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32)); // fd
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_file_close", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[fd_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in file_exists function
                if function == "file_exists" {
                    // file_exists(path: String) -> Bool
                    let path_arg = args.iter().find(|arg| arg.name == "path")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_exists missing 'path' parameter".to_string()))?;

                    let path_val = Self::generate_expression_helper(builder, &path_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // path string pointer
                        sig.returns.push(AbiParam::new(I32)); // bool (0 or 1)
                        sig
                    };

                    let func_id = module.declare_function("plat_file_exists", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[path_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in file_size function
                if function == "file_size" {
                    // file_size(path: String) -> Result<Int64, String>
                    let path_arg = args.iter().find(|arg| arg.name == "path")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_size missing 'path' parameter".to_string()))?;

                    let path_val = Self::generate_expression_helper(builder, &path_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // path string pointer
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_file_size", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[path_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in file_is_dir function
                if function == "file_is_dir" {
                    // file_is_dir(path: String) -> Bool
                    let path_arg = args.iter().find(|arg| arg.name == "path")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_is_dir missing 'path' parameter".to_string()))?;

                    let path_val = Self::generate_expression_helper(builder, &path_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // path string pointer
                        sig.returns.push(AbiParam::new(I32)); // bool (0 or 1)
                        sig
                    };

                    let func_id = module.declare_function("plat_file_is_dir", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[path_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in file_delete function
                if function == "file_delete" {
                    // file_delete(path: String) -> Result<Bool, String>
                    let path_arg = args.iter().find(|arg| arg.name == "path")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_delete missing 'path' parameter".to_string()))?;

                    let path_val = Self::generate_expression_helper(builder, &path_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // path string pointer
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_file_delete", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[path_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in file_rename function
                if function == "file_rename" {
                    // file_rename(old_path: String, new_path: String) -> Result<Bool, String>
                    let old_path_arg = args.iter().find(|arg| arg.name == "old_path")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_rename missing 'old_path' parameter".to_string()))?;

                    let new_path_arg = args.iter().find(|arg| arg.name == "new_path")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_rename missing 'new_path' parameter".to_string()))?;

                    let old_path_val = Self::generate_expression_helper(builder, &old_path_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let new_path_val = Self::generate_expression_helper(builder, &new_path_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // old_path string pointer
                        sig.params.push(AbiParam::new(I64)); // new_path string pointer
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_file_rename", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[old_path_val, new_path_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in dir_create function
                if function == "dir_create" {
                    // dir_create(path: String) -> Result<Bool, String>
                    let path_arg = args.iter().find(|arg| arg.name == "path")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("dir_create missing 'path' parameter".to_string()))?;

                    let path_val = Self::generate_expression_helper(builder, &path_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // path string pointer
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_dir_create", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[path_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in dir_create_all function
                if function == "dir_create_all" {
                    // dir_create_all(path: String) -> Result<Bool, String>
                    let path_arg = args.iter().find(|arg| arg.name == "path")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("dir_create_all missing 'path' parameter".to_string()))?;

                    let path_val = Self::generate_expression_helper(builder, &path_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // path string pointer
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_dir_create_all", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[path_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in dir_remove function
                if function == "dir_remove" {
                    // dir_remove(path: String) -> Result<Bool, String>
                    let path_arg = args.iter().find(|arg| arg.name == "path")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("dir_remove missing 'path' parameter".to_string()))?;

                    let path_val = Self::generate_expression_helper(builder, &path_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // path string pointer
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_dir_remove", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[path_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in dir_list function
                if function == "dir_list" {
                    // dir_list(path: String) -> Result<String, String>
                    let path_arg = args.iter().find(|arg| arg.name == "path")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("dir_list missing 'path' parameter".to_string()))?;

                    let path_val = Self::generate_expression_helper(builder, &path_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // path string pointer
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_dir_list", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[path_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in file_read_binary function
                if function == "file_read_binary" {
                    // file_read_binary(fd: Int32, max_bytes: Int32) -> Result<List[Int8], String>
                    let fd_arg = args.iter().find(|arg| arg.name == "fd")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_read_binary missing 'fd' parameter".to_string()))?;
                    let max_bytes_arg = args.iter().find(|arg| arg.name == "max_bytes")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_read_binary missing 'max_bytes' parameter".to_string()))?;

                    let fd_val = Self::generate_expression_helper(builder, &fd_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let max_bytes_val = Self::generate_expression_helper(builder, &max_bytes_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32)); // fd
                        sig.params.push(AbiParam::new(I32)); // max_bytes
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_file_read_binary", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[fd_val, max_bytes_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in file_write_binary function
                if function == "file_write_binary" {
                    // file_write_binary(fd: Int32, data: List[Int8]) -> Result<Int32, String>
                    let fd_arg = args.iter().find(|arg| arg.name == "fd")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_write_binary missing 'fd' parameter".to_string()))?;
                    let data_arg = args.iter().find(|arg| arg.name == "data")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_write_binary missing 'data' parameter".to_string()))?;

                    let fd_val = Self::generate_expression_helper(builder, &fd_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let data_val = Self::generate_expression_helper(builder, &data_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32)); // fd
                        sig.params.push(AbiParam::new(I64)); // array pointer
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_file_write_binary", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[fd_val, data_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in file_seek function
                if function == "file_seek" {
                    // file_seek(fd: Int32, offset: Int64, whence: Int32) -> Result<Int64, String>
                    let fd_arg = args.iter().find(|arg| arg.name == "fd")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_seek missing 'fd' parameter".to_string()))?;
                    let offset_arg = args.iter().find(|arg| arg.name == "offset")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_seek missing 'offset' parameter".to_string()))?;
                    let whence_arg = args.iter().find(|arg| arg.name == "whence")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_seek missing 'whence' parameter".to_string()))?;

                    let fd_val = Self::generate_expression_helper(builder, &fd_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let offset_val = Self::generate_expression_helper(builder, &offset_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let whence_val = Self::generate_expression_helper(builder, &whence_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32)); // fd
                        sig.params.push(AbiParam::new(I64)); // offset
                        sig.params.push(AbiParam::new(I32)); // whence
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_file_seek", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[fd_val, offset_val, whence_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in file_tell function
                if function == "file_tell" {
                    // file_tell(fd: Int32) -> Result<Int64, String>
                    let fd_arg = args.iter().find(|arg| arg.name == "fd")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_tell missing 'fd' parameter".to_string()))?;

                    let fd_val = Self::generate_expression_helper(builder, &fd_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32)); // fd
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_file_tell", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[fd_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in file_rewind function
                if function == "file_rewind" {
                    // file_rewind(fd: Int32) -> Result<Bool, String>
                    let fd_arg = args.iter().find(|arg| arg.name == "fd")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_rewind missing 'fd' parameter".to_string()))?;

                    let fd_val = Self::generate_expression_helper(builder, &fd_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32)); // fd
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_file_rewind", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[fd_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in file_chmod function
                if function == "file_chmod" {
                    // file_chmod(path: String, mode: Int32) -> Result<Bool, String>
                    let path_arg = args.iter().find(|arg| arg.name == "path")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_chmod missing 'path' parameter".to_string()))?;

                    let mode_arg = args.iter().find(|arg| arg.name == "mode")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_chmod missing 'mode' parameter".to_string()))?;

                    let path_val = Self::generate_expression_helper(builder, &path_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let mode_val = Self::generate_expression_helper(builder, &mode_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // path (string pointer)
                        sig.params.push(AbiParam::new(I32)); // mode
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_file_chmod", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[path_val, mode_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in file_get_permissions function
                if function == "file_get_permissions" {
                    // file_get_permissions(path: String) -> Result<Int32, String>
                    let path_arg = args.iter().find(|arg| arg.name == "path")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_get_permissions missing 'path' parameter".to_string()))?;

                    let path_val = Self::generate_expression_helper(builder, &path_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // path (string pointer)
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_file_get_permissions", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[path_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in file_modified_time function
                if function == "file_modified_time" {
                    // file_modified_time(path: String) -> Result<Int64, String>
                    let path_arg = args.iter().find(|arg| arg.name == "path")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_modified_time missing 'path' parameter".to_string()))?;

                    let path_val = Self::generate_expression_helper(builder, &path_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // path (string pointer)
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_file_modified_time", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[path_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in file_created_time function
                if function == "file_created_time" {
                    // file_created_time(path: String) -> Result<Int64, String>
                    let path_arg = args.iter().find(|arg| arg.name == "path")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_created_time missing 'path' parameter".to_string()))?;

                    let path_val = Self::generate_expression_helper(builder, &path_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // path (string pointer)
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_file_created_time", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[path_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in symlink_create function
                if function == "symlink_create" {
                    // symlink_create(target: String, link: String) -> Result<Bool, String>
                    let target_arg = args.iter().find(|arg| arg.name == "target")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("symlink_create missing 'target' parameter".to_string()))?;

                    let link_arg = args.iter().find(|arg| arg.name == "link")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("symlink_create missing 'link' parameter".to_string()))?;

                    let target_val = Self::generate_expression_helper(builder, &target_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let link_val = Self::generate_expression_helper(builder, &link_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // target (string pointer)
                        sig.params.push(AbiParam::new(I64)); // link (string pointer)
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_symlink_create", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[target_val, link_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in symlink_read function
                if function == "symlink_read" {
                    // symlink_read(path: String) -> Result<String, String>
                    let path_arg = args.iter().find(|arg| arg.name == "path")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("symlink_read missing 'path' parameter".to_string()))?;

                    let path_val = Self::generate_expression_helper(builder, &path_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // path (string pointer)
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_symlink_read", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[path_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in file_is_symlink function
                if function == "file_is_symlink" {
                    // file_is_symlink(path: String) -> Bool
                    let path_arg = args.iter().find(|arg| arg.name == "path")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("file_is_symlink missing 'path' parameter".to_string()))?;

                    let path_val = Self::generate_expression_helper(builder, &path_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // path (string pointer)
                        sig.returns.push(AbiParam::new(I32)); // Bool (i32)
                        sig
                    };

                    let func_id = module.declare_function("plat_file_is_symlink", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[path_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in symlink_delete function
                if function == "symlink_delete" {
                    // symlink_delete(path: String) -> Result<Bool, String>
                    let path_arg = args.iter().find(|arg| arg.name == "path")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("symlink_delete missing 'path' parameter".to_string()))?;

                    let path_val = Self::generate_expression_helper(builder, &path_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // path (string pointer)
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_symlink_delete", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[path_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in regex_compile function
                if function == "regex_compile" {
                    // regex_compile(pattern: String) -> Result<Int32, String>
                    let pattern_arg = args.iter().find(|arg| arg.name == "pattern")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("regex_compile missing 'pattern' parameter".to_string()))?;

                    let pattern_val = Self::generate_expression_helper(builder, &pattern_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // pattern (string pointer)
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_regex_compile", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[pattern_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in regex_is_match function
                if function == "regex_is_match" {
                    // regex_is_match(regex_id: Int32, text: String) -> Bool
                    let regex_id_arg = args.iter().find(|arg| arg.name == "regex_id")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("regex_is_match missing 'regex_id' parameter".to_string()))?;
                    let text_arg = args.iter().find(|arg| arg.name == "text")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("regex_is_match missing 'text' parameter".to_string()))?;

                    let regex_id_val = Self::generate_expression_helper(builder, &regex_id_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let text_val = Self::generate_expression_helper(builder, &text_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32)); // regex_id
                        sig.params.push(AbiParam::new(I64)); // text (string pointer)
                        sig.returns.push(AbiParam::new(I32)); // Bool (0 or 1)
                        sig
                    };

                    let func_id = module.declare_function("plat_regex_is_match", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[regex_id_val, text_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in regex_find function
                if function == "regex_find" {
                    // regex_find(regex_id: Int32, text: String) -> Option<String>
                    let regex_id_arg = args.iter().find(|arg| arg.name == "regex_id")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("regex_find missing 'regex_id' parameter".to_string()))?;
                    let text_arg = args.iter().find(|arg| arg.name == "text")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("regex_find missing 'text' parameter".to_string()))?;

                    let regex_id_val = Self::generate_expression_helper(builder, &regex_id_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let text_val = Self::generate_expression_helper(builder, &text_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32)); // regex_id
                        sig.params.push(AbiParam::new(I64)); // text (string pointer)
                        sig.returns.push(AbiParam::new(I64)); // Option enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_regex_find", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[regex_id_val, text_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in regex_find_all function
                if function == "regex_find_all" {
                    // regex_find_all(regex_id: Int32, text: String) -> List<String>
                    let regex_id_arg = args.iter().find(|arg| arg.name == "regex_id")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("regex_find_all missing 'regex_id' parameter".to_string()))?;
                    let text_arg = args.iter().find(|arg| arg.name == "text")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("regex_find_all missing 'text' parameter".to_string()))?;

                    let regex_id_val = Self::generate_expression_helper(builder, &regex_id_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let text_val = Self::generate_expression_helper(builder, &text_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32)); // regex_id
                        sig.params.push(AbiParam::new(I64)); // text (string pointer)
                        sig.returns.push(AbiParam::new(I64)); // List array pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_regex_find_all", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[regex_id_val, text_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in regex_replace function
                if function == "regex_replace" {
                    // regex_replace(regex_id: Int32, text: String, replacement: String) -> String
                    let regex_id_arg = args.iter().find(|arg| arg.name == "regex_id")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("regex_replace missing 'regex_id' parameter".to_string()))?;
                    let text_arg = args.iter().find(|arg| arg.name == "text")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("regex_replace missing 'text' parameter".to_string()))?;
                    let replacement_arg = args.iter().find(|arg| arg.name == "replacement")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("regex_replace missing 'replacement' parameter".to_string()))?;

                    let regex_id_val = Self::generate_expression_helper(builder, &regex_id_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let text_val = Self::generate_expression_helper(builder, &text_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let replacement_val = Self::generate_expression_helper(builder, &replacement_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32)); // regex_id
                        sig.params.push(AbiParam::new(I64)); // text (string pointer)
                        sig.params.push(AbiParam::new(I64)); // replacement (string pointer)
                        sig.returns.push(AbiParam::new(I64)); // Result string pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_regex_replace", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[regex_id_val, text_val, replacement_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in regex_replace_all function
                if function == "regex_replace_all" {
                    // regex_replace_all(regex_id: Int32, text: String, replacement: String) -> String
                    let regex_id_arg = args.iter().find(|arg| arg.name == "regex_id")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("regex_replace_all missing 'regex_id' parameter".to_string()))?;
                    let text_arg = args.iter().find(|arg| arg.name == "text")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("regex_replace_all missing 'text' parameter".to_string()))?;
                    let replacement_arg = args.iter().find(|arg| arg.name == "replacement")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("regex_replace_all missing 'replacement' parameter".to_string()))?;

                    let regex_id_val = Self::generate_expression_helper(builder, &regex_id_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let text_val = Self::generate_expression_helper(builder, &text_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let replacement_val = Self::generate_expression_helper(builder, &replacement_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32)); // regex_id
                        sig.params.push(AbiParam::new(I64)); // text (string pointer)
                        sig.params.push(AbiParam::new(I64)); // replacement (string pointer)
                        sig.returns.push(AbiParam::new(I64)); // Result string pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_regex_replace_all", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[regex_id_val, text_val, replacement_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in regex_split function
                if function == "regex_split" {
                    // regex_split(regex_id: Int32, text: String) -> List<String>
                    let regex_id_arg = args.iter().find(|arg| arg.name == "regex_id")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("regex_split missing 'regex_id' parameter".to_string()))?;
                    let text_arg = args.iter().find(|arg| arg.name == "text")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("regex_split missing 'text' parameter".to_string()))?;

                    let regex_id_val = Self::generate_expression_helper(builder, &regex_id_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let text_val = Self::generate_expression_helper(builder, &text_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32)); // regex_id
                        sig.params.push(AbiParam::new(I64)); // text (string pointer)
                        sig.returns.push(AbiParam::new(I64)); // List array pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_regex_split", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[regex_id_val, text_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in regex_free function
                if function == "regex_free" {
                    // regex_free(regex_id: Int32) -> Result<Bool, String>
                    let regex_id_arg = args.iter().find(|arg| arg.name == "regex_id")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("regex_free missing 'regex_id' parameter".to_string()))?;

                    let regex_id_val = Self::generate_expression_helper(builder, &regex_id_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32)); // regex_id
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_regex_free", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[regex_id_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in plat_gc_collect function
                if function == "plat_gc_collect" {
                    // plat_gc_collect() -> Unit
                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        // No parameters, no return value
                        sig
                    };

                    let func_id = module.declare_function("plat_gc_collect", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    builder.ins().call(func_ref, &[]);
                    // Return Unit (represented as 0)
                    return Ok(builder.ins().iconst(I64, 0));
                }

                // Handle built-in channel_init function
                if function == "channel_init" {
                    // channel_init<T>(capacity: Int32) -> Channel<T>
                    let capacity_arg = args.iter().find(|arg| arg.name == "capacity")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("channel_init missing 'capacity' parameter".to_string()))?;

                    let capacity_val = Self::generate_expression_helper(builder, &capacity_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    // TODO: Infer the channel element type from context
                    // For now, default to Int32
                    let channel_func_name = "plat_channel_new_i32";

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32)); // capacity
                        sig.returns.push(AbiParam::new(I64)); // channel ID
                        sig
                    };

                    let func_id = module.declare_function(channel_func_name, Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[capacity_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in time_now function
                if function == "time_now" {
                    // time_now() -> Int64
                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.returns.push(AbiParam::new(I64)); // timestamp in milliseconds
                        sig
                    };

                    let func_id = module.declare_function("plat_time_now", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in time_sleep function
                if function == "time_sleep" {
                    // time_sleep(millis: Int64) -> Bool
                    let millis_arg = args.iter().find(|arg| arg.name == "millis")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("time_sleep missing 'millis' parameter".to_string()))?;

                    let millis_val = Self::generate_expression_helper(builder, &millis_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // milliseconds
                        sig
                    };

                    let func_id = module.declare_function("plat_time_sleep", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    builder.ins().call(func_ref, &[millis_val]);
                    // Return true (Bool is represented as i32)
                    return Ok(builder.ins().iconst(I32, 1));
                }

                // Handle built-in print_no_newline function
                if function == "print_no_newline" {
                    // print_no_newline(value: String) -> Unit
                    let value_arg = args.iter().find(|arg| arg.name == "value")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("print_no_newline missing 'value' parameter".to_string()))?;

                    let value_val = Self::generate_expression_helper(builder, &value_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // String pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_print_no_newline", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    builder.ins().call(func_ref, &[value_val]);
                    // Return unit (represented as 0)
                    return Ok(builder.ins().iconst(I32, 0));
                }

                // Handle built-in println function
                if function == "println" {
                    // println(value: String) -> Unit
                    let value_arg = args.iter().find(|arg| arg.name == "value")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("println missing 'value' parameter".to_string()))?;

                    let value_val = Self::generate_expression_helper(builder, &value_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // String pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_println", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    builder.ins().call(func_ref, &[value_val]);
                    // Return unit (represented as 0)
                    return Ok(builder.ins().iconst(I32, 0));
                }

                // Handle built-in eprintln function
                if function == "eprintln" {
                    // eprintln(value: String) -> Unit
                    let value_arg = args.iter().find(|arg| arg.name == "value")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("eprintln missing 'value' parameter".to_string()))?;

                    let value_val = Self::generate_expression_helper(builder, &value_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // String pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_eprintln", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    builder.ins().call(func_ref, &[value_val]);
                    // Return unit (represented as 0)
                    return Ok(builder.ins().iconst(I32, 0));
                }

                // Handle built-in flush_stdout function
                if function == "flush_stdout" {
                    // flush_stdout() -> Unit
                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig
                    };

                    let func_id = module.declare_function("plat_flush_stdout", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    builder.ins().call(func_ref, &[]);
                    // Return unit (represented as 0)
                    return Ok(builder.ins().iconst(I32, 0));
                }

                // Handle built-in datetime_from_millis function
                if function == "datetime_from_millis" {
                    // datetime_from_millis(millis: Int64) -> Int64
                    let millis_arg = args.iter().find(|arg| arg.name == "millis")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_from_millis missing 'millis' parameter".to_string()))?;

                    let millis_val = Self::generate_expression_helper(builder, &millis_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // milliseconds
                        sig.returns.push(AbiParam::new(I64)); // timestamp
                        sig
                    };

                    let func_id = module.declare_function("plat_datetime_from_millis", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[millis_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in datetime_from_components function
                if function == "datetime_from_components" {
                    // datetime_from_components(year: Int32, month: Int32, day: Int32, hour: Int32, minute: Int32, second: Int32) -> Int64
                    let year_arg = args.iter().find(|arg| arg.name == "year")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_from_components missing 'year' parameter".to_string()))?;
                    let month_arg = args.iter().find(|arg| arg.name == "month")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_from_components missing 'month' parameter".to_string()))?;
                    let day_arg = args.iter().find(|arg| arg.name == "day")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_from_components missing 'day' parameter".to_string()))?;
                    let hour_arg = args.iter().find(|arg| arg.name == "hour")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_from_components missing 'hour' parameter".to_string()))?;
                    let minute_arg = args.iter().find(|arg| arg.name == "minute")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_from_components missing 'minute' parameter".to_string()))?;
                    let second_arg = args.iter().find(|arg| arg.name == "second")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_from_components missing 'second' parameter".to_string()))?;

                    let year_val = Self::generate_expression_helper(builder, &year_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let month_val = Self::generate_expression_helper(builder, &month_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let day_val = Self::generate_expression_helper(builder, &day_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let hour_val = Self::generate_expression_helper(builder, &hour_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let minute_val = Self::generate_expression_helper(builder, &minute_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let second_val = Self::generate_expression_helper(builder, &second_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32)); // year
                        sig.params.push(AbiParam::new(I32)); // month
                        sig.params.push(AbiParam::new(I32)); // day
                        sig.params.push(AbiParam::new(I32)); // hour
                        sig.params.push(AbiParam::new(I32)); // minute
                        sig.params.push(AbiParam::new(I32)); // second
                        sig.returns.push(AbiParam::new(I64)); // timestamp
                        sig
                    };

                    let func_id = module.declare_function("plat_datetime_from_components", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[year_val, month_val, day_val, hour_val, minute_val, second_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in datetime_now_utc function
                if function == "datetime_now_utc" {
                    // datetime_now_utc() -> Int64
                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.returns.push(AbiParam::new(I64)); // timestamp
                        sig
                    };

                    let func_id = module.declare_function("plat_datetime_now_utc", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in datetime_now_local function
                if function == "datetime_now_local" {
                    // datetime_now_local() -> Int64
                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.returns.push(AbiParam::new(I64)); // timestamp
                        sig
                    };

                    let func_id = module.declare_function("plat_datetime_now_local", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in datetime_parse_iso function
                if function == "datetime_parse_iso" {
                    // datetime_parse_iso(s: String) -> Result<Int64, String>
                    let s_arg = args.iter().find(|arg| arg.name == "s")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_parse_iso missing 's' parameter".to_string()))?;

                    let s_val = Self::generate_expression_helper(builder, &s_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // string pointer
                        sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_datetime_parse_iso", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[s_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in datetime_format_iso function
                if function == "datetime_format_iso" {
                    // datetime_format_iso(millis: Int64) -> String
                    let millis_arg = args.iter().find(|arg| arg.name == "millis")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_format_iso missing 'millis' parameter".to_string()))?;

                    let millis_val = Self::generate_expression_helper(builder, &millis_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // milliseconds
                        sig.returns.push(AbiParam::new(I64)); // string pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_datetime_format_iso", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[millis_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in datetime_format function
                if function == "datetime_format" {
                    // datetime_format(millis: Int64, fmt: String) -> String
                    let millis_arg = args.iter().find(|arg| arg.name == "millis")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_format missing 'millis' parameter".to_string()))?;
                    let fmt_arg = args.iter().find(|arg| arg.name == "fmt")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_format missing 'fmt' parameter".to_string()))?;

                    let millis_val = Self::generate_expression_helper(builder, &millis_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let fmt_val = Self::generate_expression_helper(builder, &fmt_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // milliseconds
                        sig.params.push(AbiParam::new(I64)); // format string pointer
                        sig.returns.push(AbiParam::new(I64)); // string pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_datetime_format", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[millis_val, fmt_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in datetime_year function
                if function == "datetime_year" {
                    // datetime_year(millis: Int64) -> Int32
                    let millis_arg = args.iter().find(|arg| arg.name == "millis")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_year missing 'millis' parameter".to_string()))?;

                    let millis_val = Self::generate_expression_helper(builder, &millis_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // milliseconds
                        sig.returns.push(AbiParam::new(I32)); // year
                        sig
                    };

                    let func_id = module.declare_function("plat_datetime_year", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[millis_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in datetime_month function
                if function == "datetime_month" {
                    // datetime_month(millis: Int64) -> Int32
                    let millis_arg = args.iter().find(|arg| arg.name == "millis")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_month missing 'millis' parameter".to_string()))?;

                    let millis_val = Self::generate_expression_helper(builder, &millis_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // milliseconds
                        sig.returns.push(AbiParam::new(I32)); // month
                        sig
                    };

                    let func_id = module.declare_function("plat_datetime_month", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[millis_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in datetime_day function
                if function == "datetime_day" {
                    // datetime_day(millis: Int64) -> Int32
                    let millis_arg = args.iter().find(|arg| arg.name == "millis")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_day missing 'millis' parameter".to_string()))?;

                    let millis_val = Self::generate_expression_helper(builder, &millis_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // milliseconds
                        sig.returns.push(AbiParam::new(I32)); // day
                        sig
                    };

                    let func_id = module.declare_function("plat_datetime_day", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[millis_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in datetime_hour function
                if function == "datetime_hour" {
                    // datetime_hour(millis: Int64) -> Int32
                    let millis_arg = args.iter().find(|arg| arg.name == "millis")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_hour missing 'millis' parameter".to_string()))?;

                    let millis_val = Self::generate_expression_helper(builder, &millis_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // milliseconds
                        sig.returns.push(AbiParam::new(I32)); // hour
                        sig
                    };

                    let func_id = module.declare_function("plat_datetime_hour", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[millis_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in datetime_minute function
                if function == "datetime_minute" {
                    // datetime_minute(millis: Int64) -> Int32
                    let millis_arg = args.iter().find(|arg| arg.name == "millis")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_minute missing 'millis' parameter".to_string()))?;

                    let millis_val = Self::generate_expression_helper(builder, &millis_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // milliseconds
                        sig.returns.push(AbiParam::new(I32)); // minute
                        sig
                    };

                    let func_id = module.declare_function("plat_datetime_minute", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[millis_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in datetime_second function
                if function == "datetime_second" {
                    // datetime_second(millis: Int64) -> Int32
                    let millis_arg = args.iter().find(|arg| arg.name == "millis")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_second missing 'millis' parameter".to_string()))?;

                    let millis_val = Self::generate_expression_helper(builder, &millis_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // milliseconds
                        sig.returns.push(AbiParam::new(I32)); // second
                        sig
                    };

                    let func_id = module.declare_function("plat_datetime_second", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[millis_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in datetime_day_of_week function
                if function == "datetime_day_of_week" {
                    // datetime_day_of_week(millis: Int64) -> Int32
                    let millis_arg = args.iter().find(|arg| arg.name == "millis")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_day_of_week missing 'millis' parameter".to_string()))?;

                    let millis_val = Self::generate_expression_helper(builder, &millis_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // milliseconds
                        sig.returns.push(AbiParam::new(I32)); // day of week (0-6)
                        sig
                    };

                    let func_id = module.declare_function("plat_datetime_day_of_week", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[millis_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in datetime_day_of_year function
                if function == "datetime_day_of_year" {
                    // datetime_day_of_year(millis: Int64) -> Int32
                    let millis_arg = args.iter().find(|arg| arg.name == "millis")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_day_of_year missing 'millis' parameter".to_string()))?;

                    let millis_val = Self::generate_expression_helper(builder, &millis_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // milliseconds
                        sig.returns.push(AbiParam::new(I32)); // day of year (1-366)
                        sig
                    };

                    let func_id = module.declare_function("plat_datetime_day_of_year", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[millis_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in datetime_is_leap_year function
                if function == "datetime_is_leap_year" {
                    // datetime_is_leap_year(year: Int32) -> Bool
                    let year_arg = args.iter().find(|arg| arg.name == "year")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_is_leap_year missing 'year' parameter".to_string()))?;

                    let year_val = Self::generate_expression_helper(builder, &year_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32)); // year
                        sig.returns.push(AbiParam::new(I32)); // bool (i32)
                        sig
                    };

                    let func_id = module.declare_function("plat_datetime_is_leap_year", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[year_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in datetime_days_in_month function
                if function == "datetime_days_in_month" {
                    // datetime_days_in_month(year: Int32, month: Int32) -> Int32
                    let year_arg = args.iter().find(|arg| arg.name == "year")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_days_in_month missing 'year' parameter".to_string()))?;
                    let month_arg = args.iter().find(|arg| arg.name == "month")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_days_in_month missing 'month' parameter".to_string()))?;

                    let year_val = Self::generate_expression_helper(builder, &year_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let month_val = Self::generate_expression_helper(builder, &month_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32)); // year
                        sig.params.push(AbiParam::new(I32)); // month
                        sig.returns.push(AbiParam::new(I32)); // days in month
                        sig
                    };

                    let func_id = module.declare_function("plat_datetime_days_in_month", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[year_val, month_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in datetime_add_millis function
                if function == "datetime_add_millis" {
                    // datetime_add_millis(millis: Int64, add: Int64) -> Int64
                    let millis_arg = args.iter().find(|arg| arg.name == "millis")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_add_millis missing 'millis' parameter".to_string()))?;
                    let add_arg = args.iter().find(|arg| arg.name == "add")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_add_millis missing 'add' parameter".to_string()))?;

                    let millis_val = Self::generate_expression_helper(builder, &millis_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let add_val = Self::generate_expression_helper(builder, &add_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // milliseconds
                        sig.params.push(AbiParam::new(I64)); // add milliseconds
                        sig.returns.push(AbiParam::new(I64)); // new timestamp
                        sig
                    };

                    let func_id = module.declare_function("plat_datetime_add_millis", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[millis_val, add_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in datetime_timezone_offset function
                if function == "datetime_timezone_offset" {
                    // datetime_timezone_offset(millis: Int64, tz_name: String) -> Int32
                    let millis_arg = args.iter().find(|arg| arg.name == "millis")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_timezone_offset missing 'millis' parameter".to_string()))?;
                    let tz_name_arg = args.iter().find(|arg| arg.name == "tz_name")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_timezone_offset missing 'tz_name' parameter".to_string()))?;

                    let millis_val = Self::generate_expression_helper(builder, &millis_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let tz_name_val = Self::generate_expression_helper(builder, &tz_name_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // milliseconds
                        sig.params.push(AbiParam::new(I64)); // timezone name string pointer
                        sig.returns.push(AbiParam::new(I32)); // offset in seconds
                        sig
                    };

                    let func_id = module.declare_function("plat_datetime_timezone_offset", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[millis_val, tz_name_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in datetime_validate_timezone function
                if function == "datetime_validate_timezone" {
                    // datetime_validate_timezone(tz_name: String) -> Bool
                    let tz_name_arg = args.iter().find(|arg| arg.name == "tz_name")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_validate_timezone missing 'tz_name' parameter".to_string()))?;

                    let tz_name_val = Self::generate_expression_helper(builder, &tz_name_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // timezone name string pointer
                        sig.returns.push(AbiParam::new(I32)); // bool (i32)
                        sig
                    };

                    let func_id = module.declare_function("plat_datetime_validate_timezone", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[tz_name_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in datetime_compare function
                if function == "datetime_compare" {
                    // datetime_compare(millis1: Int64, millis2: Int64) -> Int32
                    let millis1_arg = args.iter().find(|arg| arg.name == "millis1")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_compare missing 'millis1' parameter".to_string()))?;
                    let millis2_arg = args.iter().find(|arg| arg.name == "millis2")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_compare missing 'millis2' parameter".to_string()))?;

                    let millis1_val = Self::generate_expression_helper(builder, &millis1_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let millis2_val = Self::generate_expression_helper(builder, &millis2_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // millis1
                        sig.params.push(AbiParam::new(I64)); // millis2
                        sig.returns.push(AbiParam::new(I32)); // comparison result (-1, 0, 1)
                        sig
                    };

                    let func_id = module.declare_function("plat_datetime_compare", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[millis1_val, millis2_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in datetime_diff_millis function
                if function == "datetime_diff_millis" {
                    // datetime_diff_millis(millis1: Int64, millis2: Int64) -> Int64
                    let millis1_arg = args.iter().find(|arg| arg.name == "millis1")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_diff_millis missing 'millis1' parameter".to_string()))?;
                    let millis2_arg = args.iter().find(|arg| arg.name == "millis2")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("datetime_diff_millis missing 'millis2' parameter".to_string()))?;

                    let millis1_val = Self::generate_expression_helper(builder, &millis1_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let millis2_val = Self::generate_expression_helper(builder, &millis2_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // millis1
                        sig.params.push(AbiParam::new(I64)); // millis2
                        sig.returns.push(AbiParam::new(I64)); // difference in millis
                        sig
                    };

                    let func_id = module.declare_function("plat_datetime_diff_millis", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[millis1_val, millis2_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in env_get function
                if function == "env_get" {
                    // env_get(name: String) -> Option<String>
                    let name_arg = args.iter().find(|arg| arg.name == "name")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("env_get missing 'name' parameter".to_string()))?;

                    let name_val = Self::generate_expression_helper(builder, &name_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // name string pointer
                        sig.returns.push(AbiParam::new(I64)); // Option enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_env_get", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[name_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in env_set function
                if function == "env_set" {
                    // env_set(name: String, value: String) -> Bool
                    let name_arg = args.iter().find(|arg| arg.name == "name")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("env_set missing 'name' parameter".to_string()))?;
                    let value_arg = args.iter().find(|arg| arg.name == "value")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("env_set missing 'value' parameter".to_string()))?;

                    let name_val = Self::generate_expression_helper(builder, &name_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let value_val = Self::generate_expression_helper(builder, &value_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // name string pointer
                        sig.params.push(AbiParam::new(I64)); // value string pointer
                        sig.returns.push(AbiParam::new(I32)); // success (1) or failure (0)
                        sig
                    };

                    let func_id = module.declare_function("plat_env_set", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[name_val, value_val]);
                    let result_i32 = builder.inst_results(call)[0];
                    // Bool is represented as i32 in Cranelift
                    return Ok(result_i32);
                }

                // Handle built-in env_vars function
                if function == "env_vars" {
                    // env_vars() -> String
                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.returns.push(AbiParam::new(I64)); // string pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_env_vars", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in env_remove function
                if function == "env_remove" {
                    // env_remove(name: String) -> Bool
                    let name_arg = args.iter().find(|arg| arg.name == "name")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("env_remove missing 'name' parameter".to_string()))?;

                    let name_val = Self::generate_expression_helper(builder, &name_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // name string pointer
                        sig.returns.push(AbiParam::new(I32)); // success (1) or failure (0)
                        sig
                    };

                    let func_id = module.declare_function("plat_env_remove", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[name_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in env_current_dir function
                if function == "env_current_dir" {
                    // env_current_dir() -> Option<String>
                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.returns.push(AbiParam::new(I64)); // Option enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_env_current_dir", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in env_set_current_dir function
                if function == "env_set_current_dir" {
                    // env_set_current_dir(path: String) -> Bool
                    let path_arg = args.iter().find(|arg| arg.name == "path")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("env_set_current_dir missing 'path' parameter".to_string()))?;

                    let path_val = Self::generate_expression_helper(builder, &path_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // path string pointer
                        sig.returns.push(AbiParam::new(I32)); // success (1) or failure (0)
                        sig
                    };

                    let func_id = module.declare_function("plat_env_set_current_dir", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[path_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in env_home_dir function
                if function == "env_home_dir" {
                    // env_home_dir() -> Option<String>
                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.returns.push(AbiParam::new(I64)); // Option enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_env_home_dir", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in env_temp_dir function
                if function == "env_temp_dir" {
                    // env_temp_dir() -> String
                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.returns.push(AbiParam::new(I64)); // string pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_env_temp_dir", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in env_exe_path function
                if function == "env_exe_path" {
                    // env_exe_path() -> Option<String>
                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.returns.push(AbiParam::new(I64)); // Option enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_env_exe_path", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in env_username function
                if function == "env_username" {
                    // env_username() -> Option<String>
                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.returns.push(AbiParam::new(I64)); // Option enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_env_username", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in env_hostname function
                if function == "env_hostname" {
                    // env_hostname() -> Option<String>
                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.returns.push(AbiParam::new(I64)); // Option enum pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_env_hostname", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in random_int function
                if function == "random_int" {
                    // random_int(min: Int64, max: Int64) -> Int64
                    let min_arg = args.iter().find(|arg| arg.name == "min")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("random_int missing 'min' parameter".to_string()))?;
                    let max_arg = args.iter().find(|arg| arg.name == "max")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("random_int missing 'max' parameter".to_string()))?;

                    let min_val = Self::generate_expression_helper(builder, &min_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let max_val = Self::generate_expression_helper(builder, &max_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // min
                        sig.params.push(AbiParam::new(I64)); // max
                        sig.returns.push(AbiParam::new(I64)); // random value
                        sig
                    };

                    let func_id = module.declare_function("plat_random_int", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[min_val, max_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in random_float function
                if function == "random_float" {
                    // random_float() -> Float64
                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.returns.push(AbiParam::new(F64)); // random value
                        sig
                    };

                    let func_id = module.declare_function("plat_random_float", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in random_int32 function
                if function == "random_int32" {
                    let min_arg = args.iter().find(|arg| arg.name == "min")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("random_int32 missing 'min' parameter".to_string()))?;
                    let max_arg = args.iter().find(|arg| arg.name == "max")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("random_int32 missing 'max' parameter".to_string()))?;

                    let min_val = Self::generate_expression_helper(builder, &min_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let max_val = Self::generate_expression_helper(builder, &max_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32));
                        sig.params.push(AbiParam::new(I32));
                        sig.returns.push(AbiParam::new(I32));
                        sig
                    };

                    let func_id = module.declare_function("plat_random_int32", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[min_val, max_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in random_int64 function
                if function == "random_int64" {
                    let min_arg = args.iter().find(|arg| arg.name == "min")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("random_int64 missing 'min' parameter".to_string()))?;
                    let max_arg = args.iter().find(|arg| arg.name == "max")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("random_int64 missing 'max' parameter".to_string()))?;

                    let min_val = Self::generate_expression_helper(builder, &min_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let max_val = Self::generate_expression_helper(builder, &max_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64));
                        sig.params.push(AbiParam::new(I64));
                        sig.returns.push(AbiParam::new(I64));
                        sig
                    };

                    let func_id = module.declare_function("plat_random_int64", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[min_val, max_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in random_float64 function
                if function == "random_float64" {
                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.returns.push(AbiParam::new(F64));
                        sig
                    };

                    let func_id = module.declare_function("plat_random_float64", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in random_float32 function
                if function == "random_float32" {
                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.returns.push(AbiParam::new(F32));
                        sig
                    };

                    let func_id = module.declare_function("plat_random_float32", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in random_float64_range function
                if function == "random_float64_range" {
                    let min_arg = args.iter().find(|arg| arg.name == "min")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("random_float64_range missing 'min' parameter".to_string()))?;
                    let max_arg = args.iter().find(|arg| arg.name == "max")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("random_float64_range missing 'max' parameter".to_string()))?;

                    let min_val = Self::generate_expression_helper(builder, &min_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let max_val = Self::generate_expression_helper(builder, &max_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(F64));
                        sig.params.push(AbiParam::new(F64));
                        sig.returns.push(AbiParam::new(F64));
                        sig
                    };

                    let func_id = module.declare_function("plat_random_float64_range", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[min_val, max_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in random_float32_range function
                if function == "random_float32_range" {
                    let min_arg = args.iter().find(|arg| arg.name == "min")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("random_float32_range missing 'min' parameter".to_string()))?;
                    let max_arg = args.iter().find(|arg| arg.name == "max")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("random_float32_range missing 'max' parameter".to_string()))?;

                    let min_val = Self::generate_expression_helper(builder, &min_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let max_val = Self::generate_expression_helper(builder, &max_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(F32));
                        sig.params.push(AbiParam::new(F32));
                        sig.returns.push(AbiParam::new(F32));
                        sig
                    };

                    let func_id = module.declare_function("plat_random_float32_range", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[min_val, max_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in random_bool function
                if function == "random_bool" {
                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.returns.push(AbiParam::new(I32));
                        sig
                    };

                    let func_id = module.declare_function("plat_random_bool", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in random_seed_create function
                if function == "random_seed_create" {
                    let seed_arg = args.iter().find(|arg| arg.name == "seed")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("random_seed_create missing 'seed' parameter".to_string()))?;

                    let seed_val = Self::generate_expression_helper(builder, &seed_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64));
                        sig.returns.push(AbiParam::new(I64));
                        sig
                    };

                    let func_id = module.declare_function("plat_random_seed_create", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[seed_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in random_int32_seeded function
                if function == "random_int32_seeded" {
                    let rng_id_arg = args.iter().find(|arg| arg.name == "rng_id")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("random_int32_seeded missing 'rng_id' parameter".to_string()))?;
                    let min_arg = args.iter().find(|arg| arg.name == "min")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("random_int32_seeded missing 'min' parameter".to_string()))?;
                    let max_arg = args.iter().find(|arg| arg.name == "max")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("random_int32_seeded missing 'max' parameter".to_string()))?;

                    let rng_id_val = Self::generate_expression_helper(builder, &rng_id_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let min_val = Self::generate_expression_helper(builder, &min_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let max_val = Self::generate_expression_helper(builder, &max_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64));
                        sig.params.push(AbiParam::new(I32));
                        sig.params.push(AbiParam::new(I32));
                        sig.returns.push(AbiParam::new(I32));
                        sig
                    };

                    let func_id = module.declare_function("plat_random_int32_seeded", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[rng_id_val, min_val, max_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in random_int64_seeded function
                if function == "random_int64_seeded" {
                    let rng_id_arg = args.iter().find(|arg| arg.name == "rng_id")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("random_int64_seeded missing 'rng_id' parameter".to_string()))?;
                    let min_arg = args.iter().find(|arg| arg.name == "min")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("random_int64_seeded missing 'min' parameter".to_string()))?;
                    let max_arg = args.iter().find(|arg| arg.name == "max")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("random_int64_seeded missing 'max' parameter".to_string()))?;

                    let rng_id_val = Self::generate_expression_helper(builder, &rng_id_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let min_val = Self::generate_expression_helper(builder, &min_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let max_val = Self::generate_expression_helper(builder, &max_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64));
                        sig.params.push(AbiParam::new(I64));
                        sig.params.push(AbiParam::new(I64));
                        sig.returns.push(AbiParam::new(I64));
                        sig
                    };

                    let func_id = module.declare_function("plat_random_int64_seeded", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[rng_id_val, min_val, max_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in random_float64_seeded function
                if function == "random_float64_seeded" {
                    let rng_id_arg = args.iter().find(|arg| arg.name == "rng_id")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("random_float64_seeded missing 'rng_id' parameter".to_string()))?;

                    let rng_id_val = Self::generate_expression_helper(builder, &rng_id_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64));
                        sig.returns.push(AbiParam::new(F64));
                        sig
                    };

                    let func_id = module.declare_function("plat_random_float64_seeded", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[rng_id_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in random_float32_seeded function
                if function == "random_float32_seeded" {
                    let rng_id_arg = args.iter().find(|arg| arg.name == "rng_id")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("random_float32_seeded missing 'rng_id' parameter".to_string()))?;

                    let rng_id_val = Self::generate_expression_helper(builder, &rng_id_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64));
                        sig.returns.push(AbiParam::new(F32));
                        sig
                    };

                    let func_id = module.declare_function("plat_random_float32_seeded", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[rng_id_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in random_float64_range_seeded function
                if function == "random_float64_range_seeded" {
                    let rng_id_arg = args.iter().find(|arg| arg.name == "rng_id")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("random_float64_range_seeded missing 'rng_id' parameter".to_string()))?;
                    let min_arg = args.iter().find(|arg| arg.name == "min")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("random_float64_range_seeded missing 'min' parameter".to_string()))?;
                    let max_arg = args.iter().find(|arg| arg.name == "max")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("random_float64_range_seeded missing 'max' parameter".to_string()))?;

                    let rng_id_val = Self::generate_expression_helper(builder, &rng_id_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let min_val = Self::generate_expression_helper(builder, &min_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let max_val = Self::generate_expression_helper(builder, &max_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64));
                        sig.params.push(AbiParam::new(F64));
                        sig.params.push(AbiParam::new(F64));
                        sig.returns.push(AbiParam::new(F64));
                        sig
                    };

                    let func_id = module.declare_function("plat_random_float64_range_seeded", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[rng_id_val, min_val, max_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in random_float32_range_seeded function
                if function == "random_float32_range_seeded" {
                    let rng_id_arg = args.iter().find(|arg| arg.name == "rng_id")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("random_float32_range_seeded missing 'rng_id' parameter".to_string()))?;
                    let min_arg = args.iter().find(|arg| arg.name == "min")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("random_float32_range_seeded missing 'min' parameter".to_string()))?;
                    let max_arg = args.iter().find(|arg| arg.name == "max")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("random_float32_range_seeded missing 'max' parameter".to_string()))?;

                    let rng_id_val = Self::generate_expression_helper(builder, &rng_id_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let min_val = Self::generate_expression_helper(builder, &min_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let max_val = Self::generate_expression_helper(builder, &max_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64));
                        sig.params.push(AbiParam::new(F32));
                        sig.params.push(AbiParam::new(F32));
                        sig.returns.push(AbiParam::new(F32));
                        sig
                    };

                    let func_id = module.declare_function("plat_random_float32_range_seeded", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[rng_id_val, min_val, max_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in random_bool_seeded function
                if function == "random_bool_seeded" {
                    let rng_id_arg = args.iter().find(|arg| arg.name == "rng_id")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("random_bool_seeded missing 'rng_id' parameter".to_string()))?;

                    let rng_id_val = Self::generate_expression_helper(builder, &rng_id_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64));
                        sig.returns.push(AbiParam::new(I32));
                        sig
                    };

                    let func_id = module.declare_function("plat_random_bool_seeded", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[rng_id_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in process_exit function
                if function == "process_exit" {
                    // process_exit(code: Int32) -> Never
                    let code_arg = args.iter().find(|arg| arg.name == "code")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("process_exit missing 'code' parameter".to_string()))?;

                    let code_val = Self::generate_expression_helper(builder, &code_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32)); // exit code
                        sig
                    };

                    let func_id = module.declare_function("plat_process_exit", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    builder.ins().call(func_ref, &[code_val]);
                    // This function doesn't return, but we need to return something for the type checker
                    // Bool is represented as i32
                    return Ok(builder.ins().iconst(I32, 0));
                }

                // Handle built-in panic function
                if function == "panic" {
                    // panic(message: String) -> Never
                    let message_arg = args.iter().find(|arg| arg.name == "message")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("panic missing 'message' parameter".to_string()))?;

                    let message_val = Self::generate_expression_helper(builder, &message_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // string pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_panic", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    builder.ins().call(func_ref, &[message_val]);
                    // This function doesn't return, but we need to return something for the type checker
                    // Bool is represented as i32
                    return Ok(builder.ins().iconst(I32, 0));
                }

                // Handle built-in process_args function
                if function == "process_args" {
                    // process_args() -> String
                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.returns.push(AbiParam::new(I64)); // string pointer
                        sig
                    };

                    let func_id = module.declare_function("plat_process_args", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in math_sqrt function
                if function == "math_sqrt" {
                    let x_arg = args.iter().find(|arg| arg.name == "x")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("math_sqrt missing 'x' parameter".to_string()))?;
                    let x_val = Self::generate_expression_helper(builder, &x_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(F64));
                        sig.returns.push(AbiParam::new(F64));
                        sig
                    };

                    let func_id = module.declare_function("plat_math_sqrt", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[x_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in math_pow function
                if function == "math_pow" {
                    let base_arg = args.iter().find(|arg| arg.name == "base")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("math_pow missing 'base' parameter".to_string()))?;
                    let exp_arg = args.iter().find(|arg| arg.name == "exponent")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("math_pow missing 'exponent' parameter".to_string()))?;
                    let base_val = Self::generate_expression_helper(builder, &base_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let exp_val = Self::generate_expression_helper(builder, &exp_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(F64));
                        sig.params.push(AbiParam::new(F64));
                        sig.returns.push(AbiParam::new(F64));
                        sig
                    };

                    let func_id = module.declare_function("plat_math_pow", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[base_val, exp_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in math trigonometric functions (single Float64 argument)
                if function == "math_sin" || function == "math_cos" || function == "math_tan" ||
                   function == "math_asin" || function == "math_acos" || function == "math_atan" ||
                   function == "math_sinh" || function == "math_cosh" || function == "math_tanh" ||
                   function == "math_exp" || function == "math_ln" || function == "math_log10" || function == "math_log2" ||
                   function == "math_floor" || function == "math_ceil" || function == "math_round" || function == "math_trunc" {
                    let x_arg = args.iter().find(|arg| arg.name == "x")
                        .ok_or_else(|| CodegenError::UnsupportedFeature(format!("{} missing 'x' parameter", function)))?;
                    let x_val = Self::generate_expression_helper(builder, &x_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(F64));
                        sig.returns.push(AbiParam::new(F64));
                        sig
                    };

                    let func_id = module.declare_function(&format!("plat_{}", function), Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[x_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in math_atan2 function
                if function == "math_atan2" {
                    let y_arg = args.iter().find(|arg| arg.name == "y")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("math_atan2 missing 'y' parameter".to_string()))?;
                    let x_arg = args.iter().find(|arg| arg.name == "x")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("math_atan2 missing 'x' parameter".to_string()))?;
                    let y_val = Self::generate_expression_helper(builder, &y_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let x_val = Self::generate_expression_helper(builder, &x_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(F64));
                        sig.params.push(AbiParam::new(F64));
                        sig.returns.push(AbiParam::new(F64));
                        sig
                    };

                    let func_id = module.declare_function("plat_math_atan2", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[y_val, x_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in math_abs functions (polymorphic)
                if function == "math_abs_i32" {
                    let x_arg = args.iter().find(|arg| arg.name == "x")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("math_abs_i32 missing 'x' parameter".to_string()))?;
                    let x_val = Self::generate_expression_helper(builder, &x_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32));
                        sig.returns.push(AbiParam::new(I32));
                        sig
                    };

                    let func_id = module.declare_function("plat_math_abs_i32", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[x_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                if function == "math_abs_i64" {
                    let x_arg = args.iter().find(|arg| arg.name == "x")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("math_abs_i64 missing 'x' parameter".to_string()))?;
                    let x_val = Self::generate_expression_helper(builder, &x_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64));
                        sig.returns.push(AbiParam::new(I64));
                        sig
                    };

                    let func_id = module.declare_function("plat_math_abs_i64", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[x_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                if function == "math_abs_f64" {
                    let x_arg = args.iter().find(|arg| arg.name == "x")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("math_abs_f64 missing 'x' parameter".to_string()))?;
                    let x_val = Self::generate_expression_helper(builder, &x_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(F64));
                        sig.returns.push(AbiParam::new(F64));
                        sig
                    };

                    let func_id = module.declare_function("plat_math_abs_f64", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[x_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in math_min functions (polymorphic)
                if function == "math_min_i32" || function == "math_max_i32" {
                    let a_arg = args.iter().find(|arg| arg.name == "a")
                        .ok_or_else(|| CodegenError::UnsupportedFeature(format!("{} missing 'a' parameter", function)))?;
                    let b_arg = args.iter().find(|arg| arg.name == "b")
                        .ok_or_else(|| CodegenError::UnsupportedFeature(format!("{} missing 'b' parameter", function)))?;
                    let a_val = Self::generate_expression_helper(builder, &a_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let b_val = Self::generate_expression_helper(builder, &b_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32));
                        sig.params.push(AbiParam::new(I32));
                        sig.returns.push(AbiParam::new(I32));
                        sig
                    };

                    let func_id = module.declare_function(&format!("plat_{}", function), Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[a_val, b_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                if function == "math_min_i64" || function == "math_max_i64" {
                    let a_arg = args.iter().find(|arg| arg.name == "a")
                        .ok_or_else(|| CodegenError::UnsupportedFeature(format!("{} missing 'a' parameter", function)))?;
                    let b_arg = args.iter().find(|arg| arg.name == "b")
                        .ok_or_else(|| CodegenError::UnsupportedFeature(format!("{} missing 'b' parameter", function)))?;
                    let a_val = Self::generate_expression_helper(builder, &a_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let b_val = Self::generate_expression_helper(builder, &b_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64));
                        sig.params.push(AbiParam::new(I64));
                        sig.returns.push(AbiParam::new(I64));
                        sig
                    };

                    let func_id = module.declare_function(&format!("plat_{}", function), Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[a_val, b_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                if function == "math_min_f64" || function == "math_max_f64" {
                    let a_arg = args.iter().find(|arg| arg.name == "a")
                        .ok_or_else(|| CodegenError::UnsupportedFeature(format!("{} missing 'a' parameter", function)))?;
                    let b_arg = args.iter().find(|arg| arg.name == "b")
                        .ok_or_else(|| CodegenError::UnsupportedFeature(format!("{} missing 'b' parameter", function)))?;
                    let a_val = Self::generate_expression_helper(builder, &a_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let b_val = Self::generate_expression_helper(builder, &b_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(F64));
                        sig.params.push(AbiParam::new(F64));
                        sig.returns.push(AbiParam::new(F64));
                        sig
                    };

                    let func_id = module.declare_function(&format!("plat_{}", function), Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[a_val, b_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in math_clamp functions (polymorphic)
                if function == "math_clamp_i32" {
                    let value_arg = args.iter().find(|arg| arg.name == "value")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("math_clamp_i32 missing 'value' parameter".to_string()))?;
                    let min_arg = args.iter().find(|arg| arg.name == "min")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("math_clamp_i32 missing 'min' parameter".to_string()))?;
                    let max_arg = args.iter().find(|arg| arg.name == "max")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("math_clamp_i32 missing 'max' parameter".to_string()))?;
                    let value_val = Self::generate_expression_helper(builder, &value_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let min_val = Self::generate_expression_helper(builder, &min_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let max_val = Self::generate_expression_helper(builder, &max_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I32));
                        sig.params.push(AbiParam::new(I32));
                        sig.params.push(AbiParam::new(I32));
                        sig.returns.push(AbiParam::new(I32));
                        sig
                    };

                    let func_id = module.declare_function("plat_math_clamp_i32", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[value_val, min_val, max_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                if function == "math_clamp_i64" {
                    let value_arg = args.iter().find(|arg| arg.name == "value")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("math_clamp_i64 missing 'value' parameter".to_string()))?;
                    let min_arg = args.iter().find(|arg| arg.name == "min")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("math_clamp_i64 missing 'min' parameter".to_string()))?;
                    let max_arg = args.iter().find(|arg| arg.name == "max")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("math_clamp_i64 missing 'max' parameter".to_string()))?;
                    let value_val = Self::generate_expression_helper(builder, &value_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let min_val = Self::generate_expression_helper(builder, &min_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let max_val = Self::generate_expression_helper(builder, &max_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64));
                        sig.params.push(AbiParam::new(I64));
                        sig.params.push(AbiParam::new(I64));
                        sig.returns.push(AbiParam::new(I64));
                        sig
                    };

                    let func_id = module.declare_function("plat_math_clamp_i64", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[value_val, min_val, max_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                if function == "math_clamp_f64" {
                    let value_arg = args.iter().find(|arg| arg.name == "value")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("math_clamp_f64 missing 'value' parameter".to_string()))?;
                    let min_arg = args.iter().find(|arg| arg.name == "min")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("math_clamp_f64 missing 'min' parameter".to_string()))?;
                    let max_arg = args.iter().find(|arg| arg.name == "max")
                        .ok_or_else(|| CodegenError::UnsupportedFeature("math_clamp_f64 missing 'max' parameter".to_string()))?;
                    let value_val = Self::generate_expression_helper(builder, &value_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let min_val = Self::generate_expression_helper(builder, &min_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let max_val = Self::generate_expression_helper(builder, &max_arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(F64));
                        sig.params.push(AbiParam::new(F64));
                        sig.params.push(AbiParam::new(F64));
                        sig.returns.push(AbiParam::new(F64));
                        sig
                    };

                    let func_id = module.declare_function("plat_math_clamp_f64", Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[value_val, min_val, max_val]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Handle built-in math constant functions
                if function == "math_pi" || function == "math_e" || function == "math_tau" {
                    let func_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.returns.push(AbiParam::new(F64));
                        sig
                    };

                    let func_id = module.declare_function(&format!("plat_{}", function), Linkage::Import, &func_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let func_ref = module.declare_func_in_func(func_id, builder.func);

                    let call = builder.ins().call(func_ref, &[]);
                    return Ok(builder.inst_results(call)[0]);
                }

                // Check if this is actually a class constructor with no arguments (e.g., Empty())
                // This happens when a class has no fields and uses a default init
                if args.is_empty() && class_metadata.contains_key(function) {
                    // This is a zero-argument class constructor
                    // Generate the same code as ConstructorCall but with no field initialization
                    let metadata = class_metadata.get(function).unwrap();
                    let class_size = metadata.size as i64;
                    let has_vtable = metadata.has_vtable;

                    // Allocate memory using GC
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

                    let size_val = builder.ins().iconst(I64, class_size);
                    let call = builder.ins().call(gc_alloc_ref, &[size_val]);
                    let class_ptr = builder.inst_results(call)[0];

                    // If this class has a vtable, store the vtable pointer at offset 0
                    if has_vtable {
                        let vtable_name = format!("{}_vtable", function);

                        // Get the address of the vtable global
                        let vtable_data_id = module.declare_data(
                            &vtable_name,
                            Linkage::Export,
                            true,
                            false,
                        ).map_err(CodegenError::ModuleError)?;

                        let vtable_ref = module.declare_data_in_func(vtable_data_id, builder.func);
                        let vtable_addr = builder.ins().global_value(I64, vtable_ref);

                        // Store vtable pointer at offset 0
                        builder.ins().store(MemFlags::new(), vtable_addr, class_ptr, 0);
                    }

                    // No field initialization needed (no fields)
                    // Return the class pointer
                    return Ok(class_ptr);
                }

                // Evaluate arguments first (needed to infer signature for cross-module calls)
                let mut arg_values = Vec::new();
                for arg in args {
                    let arg_val = Self::generate_expression_helper(builder, &arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    arg_values.push(arg_val);
                }

                // Check if this is a generic function call with type arguments
                let function_name = if let Some(type_args) = call_site_type_args.get(span) {
                    if !type_args.is_empty() {
                        // Generate mangled specialized function name
                        let specialized_name = Self::mangle_generic_name(function, type_args);
                        eprintln!("DEBUG: Generic call to '{}' with type args {:?} → specialized name '{}'", function, type_args, specialized_name);
                        specialized_name
                    } else {
                        function.to_string()
                    }
                } else {
                    function.to_string()
                };

                // Look up function in the functions map (use specialized name if applicable)
                let func_id = match functions.get(&function_name) {
                    Some(&id) => id,
                    None => {
                        // Function not found in map
                        // If it doesn't contain "::", it might be a same-module call with a simple name
                        // Try to find it in the functions map with a module prefix
                        if !function_name.contains("::") {
                            // Look for any function that ends with "::function_name" in the map
                            let suffix = format!("::{}", function_name);
                            let maybe_mangled = functions.keys()
                                .find(|k| k.ends_with(&suffix))
                                .map(|k| k.as_str());

                            if let Some(mangled_name) = maybe_mangled {
                                functions[mangled_name]
                            } else {
                                return Err(CodegenError::UndefinedFunction(function_name.clone()));
                            }
                        } else {
                            // Cross-module call - resolve aliased name to canonical name
                            // Use function_name which may be the specialized name for generic functions
                            let canonical_name = if let Some(sym_table) = symbol_table {
                                // Try to resolve the aliased name (e.g., "time::now" → "std::time::now")
                                sym_table.resolve(&function_name).unwrap_or_else(|| function_name.clone())
                            } else {
                                function_name.clone()
                            };

                            eprintln!("DEBUG: Cross-module call '{}' → canonical '{}'", function_name, canonical_name);

                            // Look up signature from symbol table using canonical name
                            let sig = {
                                let mut sig = module.make_signature();
                                sig.call_conv = CallConv::SystemV;

                                // Try to get function signature from symbol table
                                if let Some(sym_table) = symbol_table {
                                    if let Some(plat_hir::Symbol::Function(func_sig)) = sym_table.global_symbols.get(&canonical_name) {
                                        // Use actual parameter types from symbol table
                                        for (_, param_type) in &func_sig.params {
                                            let cranelift_type = Self::hir_type_to_cranelift(param_type);
                                            sig.params.push(AbiParam::new(cranelift_type));
                                        }

                                        // Use actual return type from symbol table
                                        let return_cranelift_type = Self::hir_type_to_cranelift(&func_sig.return_type);
                                        sig.returns.push(AbiParam::new(return_cranelift_type));
                                    } else {
                                        // Fallback: infer from arguments if not in symbol table
                                        for arg_val in &arg_values {
                                            let arg_type = builder.func.dfg.value_type(*arg_val);
                                            sig.params.push(AbiParam::new(arg_type));
                                        }
                                        sig.returns.push(AbiParam::new(I64)); // Default to i64 return
                                    }
                                } else {
                                    // No symbol table available - use old behavior
                                    for arg_val in &arg_values {
                                        let arg_type = builder.func.dfg.value_type(*arg_val);
                                        sig.params.push(AbiParam::new(arg_type));
                                    }
                                    sig.returns.push(AbiParam::new(I64));
                                }

                                sig
                            };

                            // Declare function using canonical name (e.g., "std::time::now")
                            module.declare_function(&canonical_name, Linkage::Import, &sig)
                                .map_err(CodegenError::ModuleError)?
                        }
                    }
                };

                // Get function reference for calling
                let func_ref = module.declare_func_in_func(func_id, builder.func);

                // Make the function call
                let call = builder.ins().call(func_ref, &arg_values);
                let results = builder.inst_results(call);

                // Return the first result (or unit if no results)
                if results.is_empty() {
                    // Function returns void, return 0
                    Ok(builder.ins().iconst(I32, 0))
                } else {
                    Ok(results[0])
                }
            }
            Expression::Index { object, index, .. } => {
                let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                let index_val = Self::generate_expression_helper(builder, index, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                // Use safe get that returns Option<T>
                let func_sig = {
                    let mut sig = module.make_signature();
                    sig.call_conv = CallConv::SystemV;
                    sig.params.push(AbiParam::new(I64)); // array pointer
                    sig.params.push(AbiParam::new(I32)); // index
                    sig.returns.push(AbiParam::new(I32)); // found (bool)
                    sig.returns.push(AbiParam::new(I64)); // value
                    sig
                };

                let func_id = module.declare_function("plat_array_get_safe", Linkage::Import, &func_sig)
                    .map_err(CodegenError::ModuleError)?;
                let func_ref = module.declare_func_in_func(func_id, builder.func);

                // Ensure index is i32 (convert from i64 if needed)
                let index_type = builder.func.dfg.value_type(index_val);
                eprintln!("DEBUG: Index type for array access: {:?}", index_type);
                let index_i32 = if index_type == I64 {
                    eprintln!("DEBUG: Converting index from i64 to i32");
                    builder.ins().ireduce(I32, index_val)
                } else {
                    index_val
                };

                let call = builder.ins().call(func_ref, &[object_val, index_i32]);
                let results = builder.inst_results(call);

                let found = results[0]; // i32: 0 or 1
                let value = results[1]; // i64

                // Compute discriminants for Option variants
                let none_disc = Self::variant_discriminant("Option", "None") as i64;
                let some_disc = Self::variant_discriminant("Option", "Some") as i64;

                // Create blocks for conditional
                let some_block = builder.create_block();
                let none_block = builder.create_block();
                let merge_block = builder.create_block();

                // Add parameter to merge block for the result
                builder.append_block_param(merge_block, I64);
                *variable_counter += 1; // Increment to avoid value number collisions

                // Branch based on found
                builder.ins().brif(found, some_block, &[], none_block, &[]);

                // Some block: create Option::Some(value)
                builder.switch_to_block(some_block);
                builder.seal_block(some_block);

                // Check if value needs heap allocation (for pointer types and 64-bit values)
                let element_type = Self::infer_element_type(object, variable_types, class_metadata);
                let needs_heap = matches!(element_type,
                    VariableType::String | VariableType::Array(_) | VariableType::Class(_) | VariableType::Enum(_)
                    | VariableType::Int64 | VariableType::Float64
                );

                let some_value = if needs_heap {
                    // Allocate: [discriminant:i32][padding:i32][value:i64]
                    let gc_alloc_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64));
                        sig.returns.push(AbiParam::new(I64));
                        sig
                    };
                    let gc_alloc_id = module.declare_function("plat_gc_alloc", Linkage::Import, &gc_alloc_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let gc_alloc_ref = module.declare_func_in_func(gc_alloc_id, builder.func);

                    let size = builder.ins().iconst(I64, 16);
                    let alloc_call = builder.ins().call(gc_alloc_ref, &[size]);
                    let ptr = builder.inst_results(alloc_call)[0];

                    let disc_val = builder.ins().iconst(I32, some_disc);
                    builder.ins().store(MemFlags::new(), disc_val, ptr, 0);
                    builder.ins().store(MemFlags::new(), value, ptr, 8);

                    ptr
                } else {
                    // Pack: discriminant in high 32 bits, value in low 32 bits
                    let disc_64 = builder.ins().iconst(I64, some_disc);
                    let disc_shifted = builder.ins().ishl_imm(disc_64, 32);
                    let value_32 = builder.ins().ireduce(I32, value);
                    let value_64 = builder.ins().uextend(I64, value_32);
                    builder.ins().bor(disc_shifted, value_64)
                };

                builder.ins().jump(merge_block, &[some_value]);

                // None block: create Option::None
                builder.switch_to_block(none_block);
                builder.seal_block(none_block);

                let none_disc_64 = builder.ins().iconst(I64, none_disc);
                let none_value = builder.ins().ishl_imm(none_disc_64, 32);

                builder.ins().jump(merge_block, &[none_value]);

                // Merge block
                builder.switch_to_block(merge_block);
                builder.seal_block(merge_block);

                let result = builder.block_params(merge_block)[0];
                Ok(result)
            }
            Expression::MethodCall { object, method, args, span, .. } => {
                eprintln!("DEBUG MethodCall: method='{}', object={:?}", method, object);

                // Check if this is a class method call FIRST (before built-in methods)
                if Self::is_class_type_with_metadata(object, variable_types, class_metadata) {
                    // Handle class methods
                    let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                    let unresolved_class_name = Self::get_class_name_with_metadata(object, variable_types, class_metadata).unwrap_or_else(|| "Unknown".to_string());

                    // Resolve the class name (e.g., collections::Int64Stack -> Int64Stack or std::collections::Int64Stack)
                    let mut class_name = Self::resolve_class_name(class_metadata, &unresolved_class_name)
                        .map(|s| s.clone())
                        .unwrap_or_else(|| unresolved_class_name.clone());

                    // If we're in a specialized context and this is a self call, use the specialized class name
                    if let Some((base_class, type_args)) = current_specialized_context {
                        // Check if the resolved class name matches the base class of our specialized context
                        // This handles calls like self.has_next() within Iterator__mono__T__count
                        if class_name == *base_class || class_name.ends_with(&format!("::{}", base_class)) {
                            // Generate the specialized class name using the same mangling as for generic functions
                            class_name = Self::mangle_generic_name(&class_name, type_args);
                            eprintln!("DEBUG: Adjusted class name for specialized context: {} with type_args {:?}", class_name, type_args);
                        }
                    }

                    // Check if this is a virtual method call that needs dynamic dispatch
                    let metadata = class_metadata.get(&class_name);
                    let is_virtual = metadata.map_or(false, |m| {
                        m.virtual_methods.iter().any(|vm| vm.name == *method)
                    });

                    // Generate arguments first (needed for both static and dynamic calls)
                    let mut call_args = vec![object_val]; // Start with self
                    for (i, arg) in args.iter().enumerate() {
                        eprintln!("DEBUG: Processing argument {} of type {:?}", i, arg);
                        let arg_val = Self::generate_expression_helper(builder, &arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        call_args.push(arg_val);
                    }

                    if is_virtual && metadata.unwrap().has_vtable {
                        // Dynamic dispatch through vtable
                        eprintln!("DEBUG: Using dynamic dispatch for virtual method '{}' on class '{}'", method, class_name);

                        // Find the vtable index for this method
                        let vtable_index = metadata.unwrap()
                            .virtual_methods.iter()
                            .find(|vm| vm.name == *method)
                            .map(|vm| vm.vtable_index)
                            .ok_or_else(|| CodegenError::UnsupportedFeature(
                                format!("Virtual method '{}' not found in vtable", method)
                            ))?;

                        // Load vtable pointer from object at offset 0
                        let vtable_ptr = builder.ins().load(I64, MemFlags::new(), object_val, 0);

                        // Calculate offset in vtable: index * 8 (size of function pointer)
                        let vtable_offset = (vtable_index * 8) as i32;

                        // Load function pointer from vtable
                        let func_ptr = builder.ins().load(I64, MemFlags::new(), vtable_ptr, vtable_offset);

                        // Create signature for the indirect call
                        let func_name = format!("{}__{}", class_name, method);
                        let func_id = *functions.get(&func_name)
                            .ok_or_else(|| CodegenError::UnsupportedFeature(
                                format!("Method function '{}' not found", func_name)
                            ))?;
                        let sig_ref = module.declarations().get_function_decl(func_id).signature.clone();
                        let sig = builder.import_signature(sig_ref);

                        // Perform indirect call through function pointer
                        let call = builder.ins().call_indirect(sig, func_ptr, &call_args);

                        // Check if the method has a return value
                        let results = builder.inst_results(call);
                        if results.is_empty() {
                            // Void method - return unit (0) as I32
                            Ok(builder.ins().iconst(I32, 0))
                        } else {
                            // Method with return value - return as-is
                            Ok(results[0])
                        }
                    } else {
                        // Static dispatch (compile-time resolution)
                        eprintln!("DEBUG: Using static dispatch for method '{}' on class '{}'", method, class_name);

                        // If class_name is already a specialized name (contains __mono__), extract base name
                        let (base_class_name, extracted_type_args) = if let Some(pos) = class_name.find("__mono__") {
                            let base = &class_name[..pos];
                            // Extract type args from the specialized name using unmangle_hir_type
                            let type_args_str = &class_name[pos + 8..];
                            let type_arg_parts: Vec<&str> = type_args_str.split("__").collect();
                            let type_args: Vec<HirType> = type_arg_parts.iter()
                                .map(|part| Self::unmangle_hir_type(part))
                                .collect();
                            (base.to_string(), Some(type_args))
                        } else {
                            (class_name.clone(), None)
                        };

                        let base_func_name = format!("{}__{}", base_class_name, method);

                        // Check if this is a method call on self within a specialized context
                        let func_name = if extracted_type_args.is_some() {
                            // class_name was already specialized, use the extracted type args
                            let type_args = extracted_type_args.as_ref().unwrap();
                            let specialized_name = Self::mangle_generic_name(&base_func_name, type_args);
                            eprintln!("DEBUG: Method call on specialized class '{}' → specialized name '{}'", class_name, specialized_name);
                            specialized_name
                        } else if matches!(object.as_ref(), Expression::Self_ { .. }) {
                            if let Some((base_class, type_args)) = current_specialized_context {
                                // We're inside a specialized method calling another method on self
                                // Use the specialized name for the target method too
                                let self_base_func_name = format!("{}__{}", base_class, method);
                                let specialized_name = Self::mangle_generic_name(&self_base_func_name, type_args);
                                eprintln!("DEBUG: Method call on self in specialized context '{}' → specialized name '{}'", base_class, specialized_name);
                                specialized_name
                            } else if let Some(type_args) = call_site_type_args.get(span) {
                                if !type_args.is_empty() {
                                    // Generic method call with explicit type arguments
                                    let specialized_name = Self::mangle_generic_name(&base_func_name, type_args);
                                    eprintln!("DEBUG: Generic method call to '{}' with type args {:?} → specialized name '{}'", base_func_name, type_args, specialized_name);
                                    specialized_name
                                } else {
                                    base_func_name
                                }
                            } else {
                                base_func_name
                            }
                        } else if let Some(type_args) = call_site_type_args.get(span) {
                            if !type_args.is_empty() {
                                // Generic method call with type arguments
                                let specialized_name = Self::mangle_generic_name(&base_func_name, type_args);
                                eprintln!("DEBUG: Generic method call to '{}' with type args {:?} → specialized name '{}'", base_func_name, type_args, specialized_name);
                                specialized_name
                            } else {
                                base_func_name
                            }
                        } else {
                            // Span lookup failed - try to find a specialized version in the functions HashMap
                            // This handles cases like string interpolation where spans don't match
                            let pattern = format!("{}__{}", base_class_name, method);
                            let specialized_matches: Vec<_> = functions.keys()
                                .filter(|k| k.starts_with(&pattern) && k.contains("__mono__"))
                                .collect();

                            if specialized_matches.len() == 1 {
                                // Found exactly one specialized version - use it
                                eprintln!("DEBUG: Span lookup failed, found unique specialized function: {}", specialized_matches[0]);
                                specialized_matches[0].clone()
                            } else if !specialized_matches.is_empty() {
                                eprintln!("DEBUG: Span lookup failed, found {} specialized functions: {:?}", specialized_matches.len(), specialized_matches);
                                // Multiple matches - can't determine which one, fall back to base name
                                base_func_name
                            } else {
                                base_func_name
                            }
                        };

                        // Try to find the function, with fallback to stdlib-prefixed names and inherited methods
                        let func_id = functions.get(&func_name).or_else(|| {
                            // If not found, try with std:: prefix for stdlib modules
                            if base_class_name.starts_with("collections::") ||
                               base_class_name.starts_with("net::") ||
                               base_class_name.starts_with("io::") ||
                               base_class_name.starts_with("time::") ||
                               base_class_name.starts_with("file::") ||
                               base_class_name.starts_with("math::") ||
                               base_class_name.starts_with("string::") ||
                               base_class_name.starts_with("http::") ||
                               base_class_name.starts_with("env::") {
                                // Use base_class_name for the full path (e.g., collections::Queue)
                                let stdlib_func_name = if func_name.contains("__mono__") {
                                    format!("std::{}", func_name)
                                } else {
                                    format!("std::{}", base_class_name).to_string() + "__" + method
                                };
                                eprintln!("DEBUG: Trying stdlib name: {}", stdlib_func_name);
                                functions.get(&stdlib_func_name)
                            } else {
                                None
                            }
                        }).or_else(|| {
                            // If not found, walk up the inheritance hierarchy to find the method
                            if let Some(impl_class) = Self::find_method_implementation(&base_class_name, method, functions, class_metadata) {
                                let inherited_func_name = format!("{}__{}", impl_class, method);
                                eprintln!("DEBUG: Method '{}' not found on '{}', found on parent '{}'", method, base_class_name, impl_class);
                                functions.get(&inherited_func_name)
                            } else {
                                None
                            }
                        }).ok_or_else(|| {
                            eprintln!("ERROR: Method function '{}' not found in functions HashMap", func_name);
                            eprintln!("ERROR: unresolved_class_name = '{}'", unresolved_class_name);
                            eprintln!("ERROR: Available functions matching pattern: {:?}",
                                functions.keys().filter(|k| k.contains(method)).collect::<Vec<_>>());
                            CodegenError::UnsupportedFeature(format!("Method function '{}' not found", func_name))
                        }).copied()?;
                        let func_ref = module.declare_func_in_func(func_id, builder.func);

                        // Get function signature to check parameter count and return type
                        let sig_ref = module.declarations().get_function_decl(func_id).signature.clone();
                        eprintln!("DEBUG: Function signature has {} params", sig_ref.params.len());

                        // Generate call
                        eprintln!("DEBUG: About to call with {} call_args", call_args.len());
                        let call = builder.ins().call(func_ref, &call_args);
                        let results = builder.inst_results(call);

                        if results.is_empty() {
                            // Void method - return unit (0) as I32
                            Ok(builder.ins().iconst(I32, 0))
                        } else {
                            // Method with return value
                            Ok(results[0])
                        }
                    }
                } else {
                    // Not a class method, check built-in methods
                    match method.as_str() {
                        "len" => {
                        if !args.is_empty() {
                            return Err(CodegenError::UnsupportedFeature("len() method takes no arguments".to_string()));
                        }

                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        // Declare plat_array_len function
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

                        // Call plat_array_len
                        let call = builder.ins().call(len_ref, &[object_val]);
                        let len_i64 = builder.inst_results(call)[0];

                        // Convert length from i64 to i32 for consistency
                        let len_i32 = builder.ins().ireduce(I32, len_i64);

                        Ok(len_i32)
                    }
                    // Type-dispatched methods
                    "length" => {
                        if !args.is_empty() {
                            return Err(CodegenError::UnsupportedFeature("length() method takes no arguments".to_string()));
                        }

                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        // Determine object type for dispatch
                        let is_set = Self::is_set_type(object, variable_types, class_metadata);
                        let is_list = Self::is_list_type(object, variable_types, class_metadata);

                        if is_set {
                            // Set length
                            let func_sig = {
                                let mut sig = module.make_signature();
                                sig.call_conv = CallConv::SystemV;
                                sig.params.push(AbiParam::new(I64)); // set pointer
                                sig.returns.push(AbiParam::new(I32)); // length as i32
                                sig
                            };

                            let func_id = module.declare_function("plat_set_length", Linkage::Import, &func_sig)
                                .map_err(CodegenError::ModuleError)?;
                            let func_ref = module.declare_func_in_func(func_id, builder.func);

                            let call = builder.ins().call(func_ref, &[object_val]);
                            Ok(builder.inst_results(call)[0])
                        } else if is_list {
                            // Array length
                            let func_sig = {
                                let mut sig = module.make_signature();
                                sig.call_conv = CallConv::SystemV;
                                sig.params.push(AbiParam::new(I64)); // array pointer
                                sig.returns.push(AbiParam::new(I64)); // length
                                sig
                            };

                            let func_id = module.declare_function("plat_array_len", Linkage::Import, &func_sig)
                                .map_err(CodegenError::ModuleError)?;
                            let func_ref = module.declare_func_in_func(func_id, builder.func);

                            let call = builder.ins().call(func_ref, &[object_val]);
                            let len_i64 = builder.inst_results(call)[0];

                            // Convert length from i64 to i32 for consistency
                            let len_i32 = builder.ins().ireduce(I32, len_i64);
                            Ok(len_i32)
                        } else {
                            // String length (default case)
                            let func_sig = {
                                let mut sig = module.make_signature();
                                sig.call_conv = CallConv::SystemV;
                                sig.params.push(AbiParam::new(I64)); // string pointer
                                sig.returns.push(AbiParam::new(I32)); // character count as i32
                                sig
                            };

                            let func_id = module.declare_function("plat_string_length", Linkage::Import, &func_sig)
                                .map_err(CodegenError::ModuleError)?;
                            let func_ref = module.declare_func_in_func(func_id, builder.func);

                            let call = builder.ins().call(func_ref, &[object_val]);
                            Ok(builder.inst_results(call)[0])
                        }
                    }
                    "concat" => {
                        if args.len() != 1 {
                            return Err(CodegenError::UnsupportedFeature("concat() method takes exactly one argument".to_string()));
                        }

                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let arg_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        let func_sig = {
                            let mut sig = module.make_signature();
                            sig.call_conv = CallConv::SystemV;
                            sig.params.push(AbiParam::new(I64)); // string1 pointer
                            sig.params.push(AbiParam::new(I64)); // string2 pointer
                            sig.returns.push(AbiParam::new(I64)); // result string pointer
                            sig
                        };

                        let func_id = module.declare_function("plat_string_concat", Linkage::Import, &func_sig)
                            .map_err(CodegenError::ModuleError)?;
                        let func_ref = module.declare_func_in_func(func_id, builder.func);

                        let call = builder.ins().call(func_ref, &[object_val, arg_val]);
                        Ok(builder.inst_results(call)[0])
                    }
                    "contains" => {
                        if args.len() != 1 {
                            return Err(CodegenError::UnsupportedFeature("contains() method takes exactly one argument".to_string()));
                        }

                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let arg_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        // Determine object type for dispatch
                        let is_set = Self::is_set_type(object, variable_types, class_metadata);

                        if is_set {
                            // Set contains
                            let value_type = Self::get_set_value_type(&args[0].value, variable_types);

                            let func_sig = {
                                let mut sig = module.make_signature();
                                sig.call_conv = CallConv::SystemV;
                                sig.params.push(AbiParam::new(I64)); // set pointer
                                sig.params.push(AbiParam::new(I64)); // value (as i64)
                                sig.params.push(AbiParam::new(I32)); // value type
                                sig.returns.push(AbiParam::new(I32)); // bool as i32
                                sig
                            };

                            let func_id = module.declare_function("plat_set_contains", Linkage::Import, &func_sig)
                                .map_err(CodegenError::ModuleError)?;
                            let func_ref = module.declare_func_in_func(func_id, builder.func);

                            // Convert value to i64 if needed
                            let value_64 = if builder.func.dfg.value_type(arg_val) == I32 {
                                builder.ins().uextend(I64, arg_val)
                            } else {
                                arg_val
                            };

                            let value_type_const = builder.ins().iconst(I32, value_type as i64);
                            let call = builder.ins().call(func_ref, &[object_val, value_64, value_type_const]);
                            Ok(builder.inst_results(call)[0])
                        } else {
                            // String contains (default case)
                            let func_sig = {
                                let mut sig = module.make_signature();
                                sig.call_conv = CallConv::SystemV;
                                sig.params.push(AbiParam::new(I64)); // string pointer
                                sig.params.push(AbiParam::new(I64)); // substring pointer
                                sig.returns.push(AbiParam::new(I32)); // bool as i32
                                sig
                            };

                            let func_id = module.declare_function("plat_string_contains", Linkage::Import, &func_sig)
                                .map_err(CodegenError::ModuleError)?;
                            let func_ref = module.declare_func_in_func(func_id, builder.func);

                            let call = builder.ins().call(func_ref, &[object_val, arg_val]);
                            Ok(builder.inst_results(call)[0])
                        }
                    }
                    "starts_with" | "ends_with" => {
                        if args.len() != 1 {
                            return Err(CodegenError::UnsupportedFeature(format!("{}() method takes exactly one argument", method)));
                        }

                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let arg_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        let func_sig = {
                            let mut sig = module.make_signature();
                            sig.call_conv = CallConv::SystemV;
                            sig.params.push(AbiParam::new(I64)); // string pointer
                            sig.params.push(AbiParam::new(I64)); // substring pointer
                            sig.returns.push(AbiParam::new(I32)); // bool as i32
                            sig
                        };

                        let func_name = format!("plat_string_{}", method);
                        let func_id = module.declare_function(&func_name, Linkage::Import, &func_sig)
                            .map_err(CodegenError::ModuleError)?;
                        let func_ref = module.declare_func_in_func(func_id, builder.func);

                        let call = builder.ins().call(func_ref, &[object_val, arg_val]);
                        Ok(builder.inst_results(call)[0])
                    }
                    "trim" | "trim_left" | "trim_right" | "to_upper" | "to_lower" => {
                        if !args.is_empty() {
                            return Err(CodegenError::UnsupportedFeature(format!("{}() method takes no arguments", method)));
                        }

                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        let func_sig = {
                            let mut sig = module.make_signature();
                            sig.call_conv = CallConv::SystemV;
                            sig.params.push(AbiParam::new(I64)); // string pointer
                            sig.returns.push(AbiParam::new(I64)); // result string pointer
                            sig
                        };

                        let func_name = format!("plat_string_{}", method);
                        let func_id = module.declare_function(&func_name, Linkage::Import, &func_sig)
                            .map_err(CodegenError::ModuleError)?;
                        let func_ref = module.declare_func_in_func(func_id, builder.func);

                        let call = builder.ins().call(func_ref, &[object_val]);
                        Ok(builder.inst_results(call)[0])
                    }
                    "replace" | "replace_all" => {
                        if args.len() != 2 {
                            return Err(CodegenError::UnsupportedFeature(format!("{}() method takes exactly two arguments", method)));
                        }

                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let from_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let to_val = Self::generate_expression_helper(builder, &args[1].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        let func_sig = {
                            let mut sig = module.make_signature();
                            sig.call_conv = CallConv::SystemV;
                            sig.params.push(AbiParam::new(I64)); // string pointer
                            sig.params.push(AbiParam::new(I64)); // from string pointer
                            sig.params.push(AbiParam::new(I64)); // to string pointer
                            sig.returns.push(AbiParam::new(I64)); // result string pointer
                            sig
                        };

                        let func_name = format!("plat_string_{}", method);
                        let func_id = module.declare_function(&func_name, Linkage::Import, &func_sig)
                            .map_err(CodegenError::ModuleError)?;
                        let func_ref = module.declare_func_in_func(func_id, builder.func);

                        let call = builder.ins().call(func_ref, &[object_val, from_val, to_val]);
                        Ok(builder.inst_results(call)[0])
                    }
                    "split" => {
                        if args.len() != 1 {
                            return Err(CodegenError::UnsupportedFeature("split() method takes exactly one argument".to_string()));
                        }

                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let delimiter_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        let func_sig = {
                            let mut sig = module.make_signature();
                            sig.call_conv = CallConv::SystemV;
                            sig.params.push(AbiParam::new(I64)); // string pointer
                            sig.params.push(AbiParam::new(I64)); // delimiter string pointer
                            sig.returns.push(AbiParam::new(I64)); // result array pointer
                            sig
                        };

                        let func_id = module.declare_function("plat_string_split", Linkage::Import, &func_sig)
                            .map_err(CodegenError::ModuleError)?;
                        let func_ref = module.declare_func_in_func(func_id, builder.func);

                        let call = builder.ins().call(func_ref, &[object_val, delimiter_val]);
                        Ok(builder.inst_results(call)[0])
                    }
                    "is_alpha" | "is_numeric" | "is_alphanumeric" => {
                        if !args.is_empty() {
                            return Err(CodegenError::UnsupportedFeature(format!("{}() method takes no arguments", method)));
                        }

                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        let func_sig = {
                            let mut sig = module.make_signature();
                            sig.call_conv = CallConv::SystemV;
                            sig.params.push(AbiParam::new(I64)); // string pointer
                            sig.returns.push(AbiParam::new(I32)); // bool as i32
                            sig
                        };

                        let func_name = format!("plat_string_{}", method);
                        let func_id = module.declare_function(&func_name, Linkage::Import, &func_sig)
                            .map_err(CodegenError::ModuleError)?;
                        let func_ref = module.declare_func_in_func(func_id, builder.func);

                        let call = builder.ins().call(func_ref, &[object_val]);
                        Ok(builder.inst_results(call)[0])
                    }
                    "parse_int" | "parse_int64" | "parse_float" | "parse_bool" => {
                        if !args.is_empty() {
                            return Err(CodegenError::UnsupportedFeature(format!("{}() method takes no arguments", method)));
                        }

                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        let func_sig = {
                            let mut sig = module.make_signature();
                            sig.call_conv = CallConv::SystemV;
                            sig.params.push(AbiParam::new(I64)); // string pointer
                            sig.returns.push(AbiParam::new(I64)); // Result enum pointer
                            sig
                        };

                        let func_name = format!("plat_string_{}", method);
                        let func_id = module.declare_function(&func_name, Linkage::Import, &func_sig)
                            .map_err(CodegenError::ModuleError)?;
                        let func_ref = module.declare_func_in_func(func_id, builder.func);

                        let call = builder.ins().call(func_ref, &[object_val]);
                        Ok(builder.inst_results(call)[0])
                    }
                    "substring" => {
                        if args.len() != 2 {
                            return Err(CodegenError::UnsupportedFeature("substring() method takes exactly two arguments (start_index, end_index)".to_string()));
                        }

                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let start_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let end_val = Self::generate_expression_helper(builder, &args[1].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        let func_sig = {
                            let mut sig = module.make_signature();
                            sig.call_conv = CallConv::SystemV;
                            sig.params.push(AbiParam::new(I64)); // string pointer
                            sig.params.push(AbiParam::new(I32)); // start_index
                            sig.params.push(AbiParam::new(I32)); // end_index
                            sig.returns.push(AbiParam::new(I64)); // result string pointer
                            sig
                        };

                        let func_id = module.declare_function("plat_string_substring", Linkage::Import, &func_sig)
                            .map_err(CodegenError::ModuleError)?;
                        let func_ref = module.declare_func_in_func(func_id, builder.func);

                        let call = builder.ins().call(func_ref, &[object_val, start_val, end_val]);
                        Ok(builder.inst_results(call)[0])
                    }
                    "char_at" => {
                        if args.len() != 1 {
                            return Err(CodegenError::UnsupportedFeature("char_at() method takes exactly one argument (index)".to_string()));
                        }

                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let index_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        let func_sig = {
                            let mut sig = module.make_signature();
                            sig.call_conv = CallConv::SystemV;
                            sig.params.push(AbiParam::new(I64)); // string pointer
                            sig.params.push(AbiParam::new(I32)); // index
                            sig.returns.push(AbiParam::new(I64)); // result string pointer (single char or empty)
                            sig
                        };

                        let func_id = module.declare_function("plat_string_char_at", Linkage::Import, &func_sig)
                            .map_err(CodegenError::ModuleError)?;
                        let func_ref = module.declare_func_in_func(func_id, builder.func);

                        let call = builder.ins().call(func_ref, &[object_val, index_val]);
                        Ok(builder.inst_results(call)[0])
                    }
                    "last_index_of" => {
                        if args.len() != 1 {
                            return Err(CodegenError::UnsupportedFeature("last_index_of() method takes exactly one argument (substring)".to_string()));
                        }

                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let substring_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        let func_sig = {
                            let mut sig = module.make_signature();
                            sig.call_conv = CallConv::SystemV;
                            sig.params.push(AbiParam::new(I64)); // string pointer
                            sig.params.push(AbiParam::new(I64)); // substring pointer
                            sig.returns.push(AbiParam::new(I32)); // result index (or -1 if not found)
                            sig
                        };

                        let func_id = module.declare_function("plat_string_last_index_of", Linkage::Import, &func_sig)
                            .map_err(CodegenError::ModuleError)?;
                        let func_ref = module.declare_func_in_func(func_id, builder.func);

                        let call = builder.ins().call(func_ref, &[object_val, substring_val]);
                        Ok(builder.inst_results(call)[0])
                    }
                    // Array methods (only for lists, not dicts)
                    "get" if Self::is_list_type(object, variable_types, class_metadata) => {
                        if args.len() != 1 {
                            return Err(CodegenError::UnsupportedFeature("get() method takes exactly one argument".to_string()));
                        }

                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let index_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        let func_sig = {
                            let mut sig = module.make_signature();
                            sig.call_conv = CallConv::SystemV;
                            sig.params.push(AbiParam::new(I64)); // array pointer
                            sig.params.push(AbiParam::new(I32)); // index
                            sig.returns.push(AbiParam::new(I32)); // found (bool)
                            sig.returns.push(AbiParam::new(I64)); // value
                            sig
                        };

                        let func_id = module.declare_function("plat_array_get_safe", Linkage::Import, &func_sig)
                            .map_err(CodegenError::ModuleError)?;
                        let func_ref = module.declare_func_in_func(func_id, builder.func);

                        // Ensure index is i32 (convert from i64 if needed)
                        let index_type = builder.func.dfg.value_type(index_val);
                        let index_i32 = if index_type == I64 {
                            builder.ins().ireduce(I32, index_val)
                        } else {
                            index_val
                        };

                        let call = builder.ins().call(func_ref, &[object_val, index_i32]);
                        let results = builder.inst_results(call);

                        // For now, return packed Option<T> as i64 (found in high bit, value in low bits)
                        // found is i32 (0 or 1), value is i64
                        let found = results[0];
                        let value = results[1];
                        let found_64 = builder.ins().uextend(I64, found);
                        let found_shifted = builder.ins().ishl_imm(found_64, 63);
                        let result = builder.ins().bor(found_shifted, value);
                        Ok(result)
                    }
                    "set" => {
                        if args.len() != 2 {
                            return Err(CodegenError::UnsupportedFeature("set() method takes exactly two arguments".to_string()));
                        }

                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let index_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let value_val = Self::generate_expression_helper(builder, &args[1].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        // Convert value to i64 if needed
                        let value_64 = if builder.func.dfg.value_type(value_val) == I32 {
                            builder.ins().uextend(I64, value_val)
                        } else {
                            value_val
                        };

                        let func_sig = {
                            let mut sig = module.make_signature();
                            sig.call_conv = CallConv::SystemV;
                            sig.params.push(AbiParam::new(I64)); // array pointer (mutable)
                            sig.params.push(AbiParam::new(I32)); // index
                            sig.params.push(AbiParam::new(I64)); // value
                            sig.returns.push(AbiParam::new(I32)); // success (bool)
                            sig
                        };

                        let func_id = module.declare_function("plat_array_set", Linkage::Import, &func_sig)
                            .map_err(CodegenError::ModuleError)?;
                        let func_ref = module.declare_func_in_func(func_id, builder.func);

                        let _call = builder.ins().call(func_ref, &[object_val, index_val, value_64]);
                        // Returns success as i32, but we're treating this as void operation for now
                        let zero = builder.ins().iconst(I32, 0);
                        Ok(zero)
                    }
                    "push" => {
                        if args.len() != 1 {
                            return Err(CodegenError::UnsupportedFeature("push() method takes exactly one argument".to_string()));
                        }

                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let value_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        // Convert value to i64 if needed
                        let value_64 = if builder.func.dfg.value_type(value_val) == I32 {
                            builder.ins().uextend(I64, value_val)
                        } else {
                            value_val
                        };

                        let func_sig = {
                            let mut sig = module.make_signature();
                            sig.call_conv = CallConv::SystemV;
                            sig.params.push(AbiParam::new(I64)); // array pointer (mutable)
                            sig.params.push(AbiParam::new(I64)); // value
                            sig.returns.push(AbiParam::new(I32)); // success (bool)
                            sig
                        };

                        let func_id = module.declare_function("plat_array_append", Linkage::Import, &func_sig)
                            .map_err(CodegenError::ModuleError)?;
                        let func_ref = module.declare_func_in_func(func_id, builder.func);

                        let _call = builder.ins().call(func_ref, &[object_val, value_64]);
                        // Returns success as i32, but we're treating this as void operation for now
                        let zero = builder.ins().iconst(I32, 0);
                        Ok(zero)
                    }
                    "pop" => {
                        if !args.is_empty() {
                            return Err(CodegenError::UnsupportedFeature("pop() method takes no arguments".to_string()));
                        }

                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        // Call plat_array_pop which returns (found: bool, value: i64)
                        let func_sig = {
                            let mut sig = module.make_signature();
                            sig.call_conv = CallConv::SystemV;
                            sig.params.push(AbiParam::new(I64)); // array pointer (mutable)
                            sig.returns.push(AbiParam::new(I32)); // found (bool)
                            sig.returns.push(AbiParam::new(I64)); // value
                            sig
                        };

                        let func_id = module.declare_function("plat_array_pop", Linkage::Import, &func_sig)
                            .map_err(CodegenError::ModuleError)?;
                        let func_ref = module.declare_func_in_func(func_id, builder.func);

                        let call = builder.ins().call(func_ref, &[object_val]);
                        let results = builder.inst_results(call);

                        let found = results[0]; // i32: 0 or 1
                        let value = results[1]; // i64

                        // Compute discriminants for Option variants
                        let none_disc = Self::variant_discriminant("Option", "None") as i64;
                        let some_disc = Self::variant_discriminant("Option", "Some") as i64;

                        // Create blocks for conditional
                        let some_block = builder.create_block();
                        let none_block = builder.create_block();
                        let merge_block = builder.create_block();

                        // Add parameter to merge block for the result
                        builder.append_block_param(merge_block, I64);
                        *variable_counter += 1; // Increment to avoid value number collisions

                        // Branch based on found
                        builder.ins().brif(found, some_block, &[], none_block, &[]);

                        // Some block: create Option::Some(value)
                        builder.switch_to_block(some_block);
                        builder.seal_block(some_block);

                        // Check if value needs heap allocation (for pointer types and 64-bit values)
                        let element_type = Self::infer_element_type(object, variable_types, class_metadata);
                        let needs_heap = matches!(element_type,
                            VariableType::String | VariableType::Array(_) | VariableType::Class(_) | VariableType::Enum(_)
                            | VariableType::Int64 | VariableType::Float64
                        );

                        let some_value = if needs_heap {
                            // Allocate: [discriminant:i32][padding:i32][value:i64]
                            let gc_alloc_sig = {
                                let mut sig = module.make_signature();
                                sig.call_conv = CallConv::SystemV;
                                sig.params.push(AbiParam::new(I64));
                                sig.returns.push(AbiParam::new(I64));
                                sig
                            };
                            let gc_alloc_id = module.declare_function("plat_gc_alloc", Linkage::Import, &gc_alloc_sig)
                                .map_err(CodegenError::ModuleError)?;
                            let gc_alloc_ref = module.declare_func_in_func(gc_alloc_id, builder.func);

                            let size = builder.ins().iconst(I64, 16);
                            let alloc_call = builder.ins().call(gc_alloc_ref, &[size]);
                            let ptr = builder.inst_results(alloc_call)[0];

                            let disc_val = builder.ins().iconst(I32, some_disc);
                            builder.ins().store(MemFlags::new(), disc_val, ptr, 0);
                            builder.ins().store(MemFlags::new(), value, ptr, 8);

                            ptr
                        } else {
                            // Pack: discriminant in high 32 bits, value in low 32 bits
                            let disc_64 = builder.ins().iconst(I64, some_disc);
                            let disc_shifted = builder.ins().ishl_imm(disc_64, 32);
                            let value_32 = builder.ins().ireduce(I32, value);
                            let value_64 = builder.ins().uextend(I64, value_32);
                            builder.ins().bor(disc_shifted, value_64)
                        };

                        builder.ins().jump(merge_block, &[some_value]);

                        // None block: create Option::None
                        builder.switch_to_block(none_block);
                        builder.seal_block(none_block);

                        let none_disc_64 = builder.ins().iconst(I64, none_disc);
                        let none_value = builder.ins().ishl_imm(none_disc_64, 32);

                        builder.ins().jump(merge_block, &[none_value]);

                        // Merge block
                        builder.switch_to_block(merge_block);
                        builder.seal_block(merge_block);

                        let result = builder.block_params(merge_block)[0];
                        Ok(result)
                    }
                    "append" => {
                        if args.len() != 1 {
                            return Err(CodegenError::UnsupportedFeature("append() method takes exactly one argument".to_string()));
                        }

                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let value_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        // Convert value to i64 if needed
                        let value_64 = if builder.func.dfg.value_type(value_val) == I32 {
                            builder.ins().uextend(I64, value_val)
                        } else {
                            value_val
                        };

                        let func_sig = {
                            let mut sig = module.make_signature();
                            sig.call_conv = CallConv::SystemV;
                            sig.params.push(AbiParam::new(I64)); // array pointer (mutable)
                            sig.params.push(AbiParam::new(I64)); // value
                            sig.returns.push(AbiParam::new(I32)); // success (bool)
                            sig
                        };

                        let func_id = module.declare_function("plat_array_append", Linkage::Import, &func_sig)
                            .map_err(CodegenError::ModuleError)?;
                        let func_ref = module.declare_func_in_func(func_id, builder.func);

                        let _call = builder.ins().call(func_ref, &[object_val, value_64]);
                        // Returns success as i32, but we're treating this as void operation for now
                        let zero = builder.ins().iconst(I32, 0);
                        Ok(zero)
                    }
                    "insert_at" => {
                        if args.len() != 2 {
                            return Err(CodegenError::UnsupportedFeature("insert_at() method takes exactly two arguments".to_string()));
                        }

                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let index_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let value_val = Self::generate_expression_helper(builder, &args[1].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        // Convert value to i64 if needed
                        let value_64 = if builder.func.dfg.value_type(value_val) == I32 {
                            builder.ins().uextend(I64, value_val)
                        } else {
                            value_val
                        };

                        let func_sig = {
                            let mut sig = module.make_signature();
                            sig.call_conv = CallConv::SystemV;
                            sig.params.push(AbiParam::new(I64)); // array pointer (mutable)
                            sig.params.push(AbiParam::new(I32)); // index
                            sig.params.push(AbiParam::new(I64)); // value
                            sig.returns.push(AbiParam::new(I32)); // success (bool)
                            sig
                        };

                        let func_id = module.declare_function("plat_array_insert_at", Linkage::Import, &func_sig)
                            .map_err(CodegenError::ModuleError)?;
                        let func_ref = module.declare_func_in_func(func_id, builder.func);

                        let _call = builder.ins().call(func_ref, &[object_val, index_val, value_64]);
                        // Returns success as i32, but we're treating this as void operation for now
                        let zero = builder.ins().iconst(I32, 0);
                        Ok(zero)
                    }
                    "remove_at" => {
                        if args.len() != 1 {
                            return Err(CodegenError::UnsupportedFeature("remove_at() method takes exactly one argument".to_string()));
                        }

                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let index_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        let func_sig = {
                            let mut sig = module.make_signature();
                            sig.call_conv = CallConv::SystemV;
                            sig.params.push(AbiParam::new(I64)); // array pointer (mutable)
                            sig.params.push(AbiParam::new(I32)); // index
                            sig.returns.push(AbiParam::new(I32)); // found (bool)
                            sig.returns.push(AbiParam::new(I64)); // value
                            sig
                        };

                        let func_id = module.declare_function("plat_array_remove_at", Linkage::Import, &func_sig)
                            .map_err(CodegenError::ModuleError)?;
                        let func_ref = module.declare_func_in_func(func_id, builder.func);

                        let call = builder.ins().call(func_ref, &[object_val, index_val]);
                        let results = builder.inst_results(call);

                        // Return packed Option<T> as i64 (found in high bit, value in low bits)
                        let found = results[0];
                        let value = results[1];
                        let found_64 = builder.ins().uextend(I64, found);
                        let found_shifted = builder.ins().ishl_imm(found_64, 63);
                        let result = builder.ins().bor(found_shifted, value);
                        Ok(result)
                    }
                    "clear" => {
                        if !args.is_empty() {
                            return Err(CodegenError::UnsupportedFeature("clear() method takes no arguments".to_string()));
                        }

                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        // Determine object type for dispatch
                        let is_set = Self::is_set_type(object, variable_types, class_metadata);
                        let is_dict = Self::is_dict_type(object, variable_types);

                        if is_set {
                            // Set clear
                            let func_sig = {
                                let mut sig = module.make_signature();
                                sig.call_conv = CallConv::SystemV;
                                sig.params.push(AbiParam::new(I64)); // set pointer
                                sig
                            };

                            let func_id = module.declare_function("plat_set_clear", Linkage::Import, &func_sig)
                                .map_err(CodegenError::ModuleError)?;
                            let func_ref = module.declare_func_in_func(func_id, builder.func);

                            builder.ins().call(func_ref, &[object_val]);
                            let zero = builder.ins().iconst(I32, 0);
                            Ok(zero) // Unit type represented as 0
                        } else if is_dict {
                            // Dict clear
                            let func_sig = {
                                let mut sig = module.make_signature();
                                sig.call_conv = CallConv::SystemV;
                                sig.params.push(AbiParam::new(I64)); // dict pointer
                                sig
                            };

                            let func_id = module.declare_function("plat_dict_clear", Linkage::Import, &func_sig)
                                .map_err(CodegenError::ModuleError)?;
                            let func_ref = module.declare_func_in_func(func_id, builder.func);

                            builder.ins().call(func_ref, &[object_val]);
                            let zero = builder.ins().iconst(I32, 0);
                            Ok(zero) // Unit type represented as 0
                        } else {
                            // Array clear (default case)
                            let func_sig = {
                                let mut sig = module.make_signature();
                                sig.call_conv = CallConv::SystemV;
                                sig.params.push(AbiParam::new(I64)); // array pointer (mutable)
                                sig.returns.push(AbiParam::new(I32)); // success (bool)
                                sig
                            };

                            let func_id = module.declare_function("plat_array_clear", Linkage::Import, &func_sig)
                                .map_err(CodegenError::ModuleError)?;
                            let func_ref = module.declare_func_in_func(func_id, builder.func);

                            let _call = builder.ins().call(func_ref, &[object_val]);
                            // Returns success as i32, but we're treating this as void operation for now
                            let zero = builder.ins().iconst(I32, 0);
                            Ok(zero)
                        }
                    }
                    "index_of" => {
                        if args.len() != 1 {
                            return Err(CodegenError::UnsupportedFeature("index_of() method takes exactly one argument".to_string()));
                        }

                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let value_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        // Convert value to i64 if needed
                        let value_64 = if builder.func.dfg.value_type(value_val) == I32 {
                            builder.ins().uextend(I64, value_val)
                        } else {
                            value_val
                        };

                        let func_sig = {
                            let mut sig = module.make_signature();
                            sig.call_conv = CallConv::SystemV;
                            sig.params.push(AbiParam::new(I64)); // array pointer
                            sig.params.push(AbiParam::new(I64)); // value to find
                            sig.returns.push(AbiParam::new(I32)); // found (bool)
                            sig.returns.push(AbiParam::new(I32)); // index
                            sig
                        };

                        let func_id = module.declare_function("plat_array_index_of", Linkage::Import, &func_sig)
                            .map_err(CodegenError::ModuleError)?;
                        let func_ref = module.declare_func_in_func(func_id, builder.func);

                        let call = builder.ins().call(func_ref, &[object_val, value_64]);
                        let results = builder.inst_results(call);

                        // Return packed Option<i32> as i64 (found in high bit, index in low bits)
                        let found = results[0];
                        let index = results[1];
                        let found_64 = builder.ins().uextend(I64, found);
                        let index_64 = builder.ins().uextend(I64, index);
                        let found_shifted = builder.ins().ishl_imm(found_64, 63);
                        let result = builder.ins().bor(found_shifted, index_64);
                        Ok(result)
                    }
                    "count" => {
                        if args.len() != 1 {
                            return Err(CodegenError::UnsupportedFeature("count() method takes exactly one argument".to_string()));
                        }

                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let value_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        // Convert value to i64 if needed
                        let value_64 = if builder.func.dfg.value_type(value_val) == I32 {
                            builder.ins().uextend(I64, value_val)
                        } else {
                            value_val
                        };

                        let func_sig = {
                            let mut sig = module.make_signature();
                            sig.call_conv = CallConv::SystemV;
                            sig.params.push(AbiParam::new(I64)); // array pointer
                            sig.params.push(AbiParam::new(I64)); // value to count
                            sig.returns.push(AbiParam::new(I32)); // count
                            sig
                        };

                        let func_id = module.declare_function("plat_array_count", Linkage::Import, &func_sig)
                            .map_err(CodegenError::ModuleError)?;
                        let func_ref = module.declare_func_in_func(func_id, builder.func);

                        let call = builder.ins().call(func_ref, &[object_val, value_64]);
                        Ok(builder.inst_results(call)[0])
                    }
                    "slice" => {
                        if args.len() != 2 {
                            return Err(CodegenError::UnsupportedFeature("slice() method takes exactly two arguments".to_string()));
                        }

                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let start_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let end_val = Self::generate_expression_helper(builder, &args[1].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        let func_sig = {
                            let mut sig = module.make_signature();
                            sig.call_conv = CallConv::SystemV;
                            sig.params.push(AbiParam::new(I64)); // array pointer
                            sig.params.push(AbiParam::new(I32)); // start index
                            sig.params.push(AbiParam::new(I32)); // end index
                            sig.returns.push(AbiParam::new(I64)); // new array pointer
                            sig
                        };

                        let func_id = module.declare_function("plat_array_slice", Linkage::Import, &func_sig)
                            .map_err(CodegenError::ModuleError)?;
                        let func_ref = module.declare_func_in_func(func_id, builder.func);

                        let call = builder.ins().call(func_ref, &[object_val, start_val, end_val]);
                        Ok(builder.inst_results(call)[0])
                    }
                    "chunk" => {
                        if args.len() != 1 {
                            return Err(CodegenError::UnsupportedFeature("chunk() method takes exactly one argument (num_chunks: Int32)".to_string()));
                        }

                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let num_chunks_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        let func_sig = {
                            let mut sig = module.make_signature();
                            sig.call_conv = CallConv::SystemV;
                            sig.params.push(AbiParam::new(I64)); // array pointer
                            sig.params.push(AbiParam::new(I32)); // num_chunks
                            sig.returns.push(AbiParam::new(I64)); // List[List[T]] pointer
                            sig
                        };

                        let func_id = module.declare_function("plat_array_chunk", Linkage::Import, &func_sig)
                            .map_err(CodegenError::ModuleError)?;
                        let func_ref = module.declare_func_in_func(func_id, builder.func);

                        let call = builder.ins().call(func_ref, &[object_val, num_chunks_val]);
                        Ok(builder.inst_results(call)[0])
                    }
                    "all" => {
                        if args.len() != 1 {
                            return Err(CodegenError::UnsupportedFeature("all() method takes exactly one argument".to_string()));
                        }

                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        // For now, use simplified version that checks if all elements are truthy
                        let func_sig = {
                            let mut sig = module.make_signature();
                            sig.call_conv = CallConv::SystemV;
                            sig.params.push(AbiParam::new(I64)); // array pointer
                            sig.returns.push(AbiParam::new(I32)); // all are truthy (bool)
                            sig
                        };

                        let func_id = module.declare_function("plat_array_all_truthy", Linkage::Import, &func_sig)
                            .map_err(CodegenError::ModuleError)?;
                        let func_ref = module.declare_func_in_func(func_id, builder.func);

                        let call = builder.ins().call(func_ref, &[object_val]);
                        Ok(builder.inst_results(call)[0])
                    }
                    "any" => {
                        if args.len() != 1 {
                            return Err(CodegenError::UnsupportedFeature("any() method takes exactly one argument".to_string()));
                        }

                        let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        // For now, use simplified version that checks if any element is truthy
                        let func_sig = {
                            let mut sig = module.make_signature();
                            sig.call_conv = CallConv::SystemV;
                            sig.params.push(AbiParam::new(I64)); // array pointer
                            sig.returns.push(AbiParam::new(I32)); // any are truthy (bool)
                            sig
                        };

                        let func_id = module.declare_function("plat_array_any_truthy", Linkage::Import, &func_sig)
                            .map_err(CodegenError::ModuleError)?;
                        let func_ref = module.declare_func_in_func(func_id, builder.func);

                        let call = builder.ins().call(func_ref, &[object_val]);
                        Ok(builder.inst_results(call)[0])
                    }
                    // Dict-specific methods
                    method_name if Self::is_dict_type(object, variable_types) => {
                        match method_name {
                            "get" => {
                                if args.len() != 1 {
                                    return Err(CodegenError::UnsupportedFeature("Dict.get() method takes exactly one argument".to_string()));
                                }

                                let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                                let key_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                                let func_sig = {
                                    let mut sig = module.make_signature();
                                    sig.call_conv = CallConv::SystemV;
                                    sig.params.push(AbiParam::new(I64)); // dict pointer
                                    sig.params.push(AbiParam::new(I64)); // key pointer
                                    sig.returns.push(AbiParam::new(I64)); // value
                                    sig
                                };

                                let func_id = module.declare_function("plat_dict_get", Linkage::Import, &func_sig)
                                    .map_err(CodegenError::ModuleError)?;
                                let func_ref = module.declare_func_in_func(func_id, builder.func);

                                let call = builder.ins().call(func_ref, &[object_val, key_val]);
                                Ok(builder.inst_results(call)[0])
                            }
                            "set" => {
                                if args.len() != 2 {
                                    return Err(CodegenError::UnsupportedFeature("Dict.set() method takes exactly two arguments".to_string()));
                                }

                                let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                                let key_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                                let value_val = Self::generate_expression_helper(builder, &args[1].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                                // Determine value type
                                let value_type = Self::get_dict_value_type(&args[1].value, variable_types);

                                let func_sig = {
                                    let mut sig = module.make_signature();
                                    sig.call_conv = CallConv::SystemV;
                                    sig.params.push(AbiParam::new(I64)); // dict pointer
                                    sig.params.push(AbiParam::new(I64)); // key pointer
                                    sig.params.push(AbiParam::new(I64)); // value
                                    sig.params.push(AbiParam::new(I32)); // value type
                                    sig.returns.push(AbiParam::new(I32)); // success
                                    sig
                                };

                                let func_id = module.declare_function("plat_dict_set", Linkage::Import, &func_sig)
                                    .map_err(CodegenError::ModuleError)?;
                                let func_ref = module.declare_func_in_func(func_id, builder.func);

                                let value_type_const = builder.ins().iconst(I32, value_type as i64);
                                let call = builder.ins().call(func_ref, &[object_val, key_val, value_val, value_type_const]);
                                Ok(builder.inst_results(call)[0])
                            }
                            "insert" => {
                                // insert() is an alias for set()
                                if args.len() != 2 {
                                    return Err(CodegenError::UnsupportedFeature("Dict.insert() method takes exactly two arguments".to_string()));
                                }

                                let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                                let key_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                                let value_val = Self::generate_expression_helper(builder, &args[1].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                                // Determine value type
                                let value_type = Self::get_dict_value_type(&args[1].value, variable_types);

                                let func_sig = {
                                    let mut sig = module.make_signature();
                                    sig.call_conv = CallConv::SystemV;
                                    sig.params.push(AbiParam::new(I64)); // dict pointer
                                    sig.params.push(AbiParam::new(I64)); // key pointer
                                    sig.params.push(AbiParam::new(I64)); // value
                                    sig.params.push(AbiParam::new(I32)); // value type
                                    sig.returns.push(AbiParam::new(I32)); // success
                                    sig
                                };

                                let func_id = module.declare_function("plat_dict_set", Linkage::Import, &func_sig)
                                    .map_err(CodegenError::ModuleError)?;
                                let func_ref = module.declare_func_in_func(func_id, builder.func);

                                let value_type_const = builder.ins().iconst(I32, value_type as i64);
                                let call = builder.ins().call(func_ref, &[object_val, key_val, value_val, value_type_const]);
                                Ok(builder.inst_results(call)[0])
                            }
                            "remove" => {
                                if args.len() != 1 {
                                    return Err(CodegenError::UnsupportedFeature("Dict.remove() method takes exactly one argument".to_string()));
                                }

                                let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                                let key_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                                let func_sig = {
                                    let mut sig = module.make_signature();
                                    sig.call_conv = CallConv::SystemV;
                                    sig.params.push(AbiParam::new(I64)); // dict pointer
                                    sig.params.push(AbiParam::new(I64)); // key pointer
                                    sig.returns.push(AbiParam::new(I64)); // removed value or 0
                                    sig
                                };

                                let func_id = module.declare_function("plat_dict_remove", Linkage::Import, &func_sig)
                                    .map_err(CodegenError::ModuleError)?;
                                let func_ref = module.declare_func_in_func(func_id, builder.func);

                                let call = builder.ins().call(func_ref, &[object_val, key_val]);
                                Ok(builder.inst_results(call)[0])
                            }
                            "clear" => {
                                if !args.is_empty() {
                                    return Err(CodegenError::UnsupportedFeature("Dict.clear() method takes no arguments".to_string()));
                                }

                                let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                                let func_sig = {
                                    let mut sig = module.make_signature();
                                    sig.call_conv = CallConv::SystemV;
                                    sig.params.push(AbiParam::new(I64)); // dict pointer
                                    sig
                                };

                                let func_id = module.declare_function("plat_dict_clear", Linkage::Import, &func_sig)
                                    .map_err(CodegenError::ModuleError)?;
                                let func_ref = module.declare_func_in_func(func_id, builder.func);

                                builder.ins().call(func_ref, &[object_val]);
                                Ok(builder.ins().iconst(I32, 0)) // Return void as 0
                            }
                            "length" => {
                                if !args.is_empty() {
                                    return Err(CodegenError::UnsupportedFeature("Dict.length() method takes no arguments".to_string()));
                                }

                                let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                                let func_sig = {
                                    let mut sig = module.make_signature();
                                    sig.call_conv = CallConv::SystemV;
                                    sig.params.push(AbiParam::new(I64)); // dict pointer
                                    sig.returns.push(AbiParam::new(I32)); // length as i32
                                    sig
                                };

                                let func_id = module.declare_function("plat_dict_len", Linkage::Import, &func_sig)
                                    .map_err(CodegenError::ModuleError)?;
                                let func_ref = module.declare_func_in_func(func_id, builder.func);

                                let call = builder.ins().call(func_ref, &[object_val]);
                                Ok(builder.inst_results(call)[0])
                            }
                            "keys" => {
                                if !args.is_empty() {
                                    return Err(CodegenError::UnsupportedFeature("Dict.keys() method takes no arguments".to_string()));
                                }

                                let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                                let func_sig = {
                                    let mut sig = module.make_signature();
                                    sig.call_conv = CallConv::SystemV;
                                    sig.params.push(AbiParam::new(I64)); // dict pointer
                                    sig.returns.push(AbiParam::new(I64)); // array pointer
                                    sig
                                };

                                let func_id = module.declare_function("plat_dict_keys", Linkage::Import, &func_sig)
                                    .map_err(CodegenError::ModuleError)?;
                                let func_ref = module.declare_func_in_func(func_id, builder.func);

                                let call = builder.ins().call(func_ref, &[object_val]);
                                Ok(builder.inst_results(call)[0])
                            }
                            "values" => {
                                if !args.is_empty() {
                                    return Err(CodegenError::UnsupportedFeature("Dict.values() method takes no arguments".to_string()));
                                }

                                let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                                let func_sig = {
                                    let mut sig = module.make_signature();
                                    sig.call_conv = CallConv::SystemV;
                                    sig.params.push(AbiParam::new(I64)); // dict pointer
                                    sig.returns.push(AbiParam::new(I64)); // array pointer
                                    sig
                                };

                                let func_id = module.declare_function("plat_dict_values", Linkage::Import, &func_sig)
                                    .map_err(CodegenError::ModuleError)?;
                                let func_ref = module.declare_func_in_func(func_id, builder.func);

                                let call = builder.ins().call(func_ref, &[object_val]);
                                Ok(builder.inst_results(call)[0])
                            }
                            "has_key" => {
                                if args.len() != 1 {
                                    return Err(CodegenError::UnsupportedFeature("Dict.has_key() method takes exactly one argument".to_string()));
                                }

                                let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                                let key_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                                let func_sig = {
                                    let mut sig = module.make_signature();
                                    sig.call_conv = CallConv::SystemV;
                                    sig.params.push(AbiParam::new(I64)); // dict pointer
                                    sig.params.push(AbiParam::new(I64)); // key pointer
                                    sig.returns.push(AbiParam::new(I32)); // bool
                                    sig
                                };

                                let func_id = module.declare_function("plat_dict_has_key", Linkage::Import, &func_sig)
                                    .map_err(CodegenError::ModuleError)?;
                                let func_ref = module.declare_func_in_func(func_id, builder.func);

                                let call = builder.ins().call(func_ref, &[object_val, key_val]);
                                Ok(builder.inst_results(call)[0])
                            }
                            "has_value" => {
                                if args.len() != 1 {
                                    return Err(CodegenError::UnsupportedFeature("Dict.has_value() method takes exactly one argument".to_string()));
                                }

                                let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                                let value_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                                // Determine value type
                                let value_type = Self::get_dict_value_type(&args[0].value, variable_types);

                                let func_sig = {
                                    let mut sig = module.make_signature();
                                    sig.call_conv = CallConv::SystemV;
                                    sig.params.push(AbiParam::new(I64)); // dict pointer
                                    sig.params.push(AbiParam::new(I64)); // value
                                    sig.params.push(AbiParam::new(I32)); // value type
                                    sig.returns.push(AbiParam::new(I32)); // bool
                                    sig
                                };

                                let func_id = module.declare_function("plat_dict_has_value", Linkage::Import, &func_sig)
                                    .map_err(CodegenError::ModuleError)?;
                                let func_ref = module.declare_func_in_func(func_id, builder.func);

                                let value_type_const = builder.ins().iconst(I32, value_type as i64);
                                let call = builder.ins().call(func_ref, &[object_val, value_val, value_type_const]);
                                Ok(builder.inst_results(call)[0])
                            }
                            "merge" => {
                                if args.len() != 1 {
                                    return Err(CodegenError::UnsupportedFeature("Dict.merge() method takes exactly one argument".to_string()));
                                }

                                let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                                let other_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                                let func_sig = {
                                    let mut sig = module.make_signature();
                                    sig.call_conv = CallConv::SystemV;
                                    sig.params.push(AbiParam::new(I64)); // dict pointer
                                    sig.params.push(AbiParam::new(I64)); // other dict pointer
                                    sig
                                };

                                let func_id = module.declare_function("plat_dict_merge", Linkage::Import, &func_sig)
                                    .map_err(CodegenError::ModuleError)?;
                                let func_ref = module.declare_func_in_func(func_id, builder.func);

                                builder.ins().call(func_ref, &[object_val, other_val]);
                                Ok(builder.ins().iconst(I32, 0)) // Return void as 0
                            }
                            "get_or" => {
                                if args.len() != 2 {
                                    return Err(CodegenError::UnsupportedFeature("Dict.get_or() method takes exactly two arguments".to_string()));
                                }

                                let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                                let key_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                                let default_val = Self::generate_expression_helper(builder, &args[1].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                                let func_sig = {
                                    let mut sig = module.make_signature();
                                    sig.call_conv = CallConv::SystemV;
                                    sig.params.push(AbiParam::new(I64)); // dict pointer
                                    sig.params.push(AbiParam::new(I64)); // key pointer
                                    sig.params.push(AbiParam::new(I64)); // default value
                                    sig.returns.push(AbiParam::new(I64)); // value or default
                                    sig
                                };

                                let func_id = module.declare_function("plat_dict_get_or", Linkage::Import, &func_sig)
                                    .map_err(CodegenError::ModuleError)?;
                                let func_ref = module.declare_func_in_func(func_id, builder.func);

                                let call = builder.ins().call(func_ref, &[object_val, key_val, default_val]);
                                Ok(builder.inst_results(call)[0])
                            }
                            _ => Err(CodegenError::UnsupportedFeature(format!("Dict method '{}' not implemented", method)))
                        }
                    }
                    // Set-only methods (not overlapping with other types)
                    "add" | "remove" | "union" | "intersection" | "difference" | "is_subset_of" | "is_superset_of" | "is_disjoint_from" if Self::is_set_type(object, variable_types, class_metadata) => {
                        match method.as_str() {
                            "add" | "remove" => {
                                if args.len() != 1 {
                                    return Err(CodegenError::UnsupportedFeature(format!("Set.{}() method takes exactly one argument", method)));
                                }

                                let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                                let value_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                                // Determine value type
                                let value_type = Self::get_set_value_type(&args[0].value, variable_types);

                                let func_sig = {
                                    let mut sig = module.make_signature();
                                    sig.call_conv = CallConv::SystemV;
                                    sig.params.push(AbiParam::new(I64)); // set pointer
                                    sig.params.push(AbiParam::new(I64)); // value (as i64)
                                    sig.params.push(AbiParam::new(I32)); // value type
                                    sig.returns.push(AbiParam::new(I32)); // bool as i32
                                    sig
                                };

                                let func_name = format!("plat_set_{}", method);
                                let func_id = module.declare_function(&func_name, Linkage::Import, &func_sig)
                                    .map_err(CodegenError::ModuleError)?;
                                let func_ref = module.declare_func_in_func(func_id, builder.func);

                                // Convert value to i64 if needed
                                let value_64 = if builder.func.dfg.value_type(value_val) == I32 {
                                    builder.ins().uextend(I64, value_val)
                                } else {
                                    value_val
                                };

                                let value_type_const = builder.ins().iconst(I32, value_type as i64);
                                let call = builder.ins().call(func_ref, &[object_val, value_64, value_type_const]);
                                Ok(builder.inst_results(call)[0])
                            }
                            "union" | "intersection" | "difference" => {
                                if args.len() != 1 {
                                    return Err(CodegenError::UnsupportedFeature(format!("Set.{}() method takes exactly one argument", method)));
                                }

                                let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                                let other_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                                let func_sig = {
                                    let mut sig = module.make_signature();
                                    sig.call_conv = CallConv::SystemV;
                                    sig.params.push(AbiParam::new(I64)); // set1 pointer
                                    sig.params.push(AbiParam::new(I64)); // set2 pointer
                                    sig.returns.push(AbiParam::new(I64)); // new set pointer
                                    sig
                                };

                                let func_name = format!("plat_set_{}", method);
                                let func_id = module.declare_function(&func_name, Linkage::Import, &func_sig)
                                    .map_err(CodegenError::ModuleError)?;
                                let func_ref = module.declare_func_in_func(func_id, builder.func);

                                let call = builder.ins().call(func_ref, &[object_val, other_val]);
                                Ok(builder.inst_results(call)[0])
                            }
                            "is_subset_of" | "is_superset_of" | "is_disjoint_from" => {
                                if args.len() != 1 {
                                    return Err(CodegenError::UnsupportedFeature(format!("Set.{}() method takes exactly one argument", method)));
                                }

                                let object_val = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                                let other_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                                let func_sig = {
                                    let mut sig = module.make_signature();
                                    sig.call_conv = CallConv::SystemV;
                                    sig.params.push(AbiParam::new(I64)); // set1 pointer
                                    sig.params.push(AbiParam::new(I64)); // set2 pointer
                                    sig.returns.push(AbiParam::new(I32)); // bool as i32
                                    sig
                                };

                                let func_name = format!("plat_set_{}", method);
                                let func_id = module.declare_function(&func_name, Linkage::Import, &func_sig)
                                    .map_err(CodegenError::ModuleError)?;
                                let func_ref = module.declare_func_in_func(func_id, builder.func);

                                let call = builder.ins().call(func_ref, &[object_val, other_val]);
                                Ok(builder.inst_results(call)[0])
                            }
                            _ => Err(CodegenError::UnsupportedFeature(format!("Set method '{}' not implemented", method)))
                        }
                    }
                    // Channel methods
                    "send" => {
                        // Channel<T>.send(value) method
                        if args.len() != 1 {
                            return Err(CodegenError::UnsupportedFeature("send() method takes exactly one argument".to_string()));
                        }

                        // Determine the channel element type from the object
                        let channel_element_type = if let Expression::Identifier { name, .. } = object.as_ref() {
                            if let Some(VariableType::Channel(inner)) = variable_types.get(name) {
                                (**inner).clone()
                            } else {
                                VariableType::Int32 // Fallback
                            }
                        } else {
                            VariableType::Int32 // Fallback
                        };

                        // Generate the channel ID and value
                        let channel_id = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let value = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        // Determine which send function to call based on element type
                        let send_func_name = match channel_element_type {
                            VariableType::Bool => "plat_channel_send_bool",
                            VariableType::Int32 => "plat_channel_send_i32",
                            VariableType::Int64 => "plat_channel_send_i64",
                            VariableType::Float32 => "plat_channel_send_f32",
                            VariableType::Float64 => "plat_channel_send_f64",
                            _ => "plat_channel_send_i32", // Fallback
                        };

                        // Get Cranelift type for the value parameter
                        let value_type = Self::variable_type_to_cranelift_type(&channel_element_type);

                        // Declare and call the send function
                        let mut send_sig = module.make_signature();
                        send_sig.call_conv = CallConv::SystemV;
                        send_sig.params.push(AbiParam::new(I64)); // Channel ID
                        send_sig.params.push(AbiParam::new(value_type)); // Value
                        send_sig.returns.push(AbiParam::new(I32)); // Success flag

                        let send_func_id = module.declare_function(send_func_name, Linkage::Import, &send_sig)
                            .map_err(CodegenError::ModuleError)?;
                        let send_func_ref = module.declare_func_in_func(send_func_id, builder.func);

                        let call = builder.ins().call(send_func_ref, &[channel_id, value]);
                        Ok(builder.inst_results(call)[0]) // Returns Unit (we ignore the success flag for now)
                    }
                    "recv" => {
                        // Channel<T>.recv() method
                        if !args.is_empty() {
                            return Err(CodegenError::UnsupportedFeature("recv() method takes no arguments".to_string()));
                        }

                        // Determine the channel element type from the object
                        let channel_element_type = if let Expression::Identifier { name, .. } = object.as_ref() {
                            if let Some(VariableType::Channel(inner)) = variable_types.get(name) {
                                (**inner).clone()
                            } else {
                                VariableType::Int32 // Fallback
                            }
                        } else {
                            VariableType::Int32 // Fallback
                        };

                        // Generate the channel ID
                        let channel_id = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        // Determine which recv function to call based on element type
                        let (recv_func_name, use_out_param) = match channel_element_type {
                            VariableType::Bool => ("plat_channel_recv_bool", false),
                            VariableType::Int32 => ("plat_channel_recv_i32", false),
                            VariableType::Int64 => ("plat_channel_recv_i64", true),
                            VariableType::Float32 => ("plat_channel_recv_f32", true),
                            VariableType::Float64 => ("plat_channel_recv_f64", true),
                            _ => ("plat_channel_recv_i32", false), // Fallback
                        };

                        if use_out_param {
                            // For i64, f32, f64: allocate stack slot and pass pointer
                            let value_type = Self::variable_type_to_cranelift_type(&channel_element_type);
                            let stack_slot = builder.create_sized_stack_slot(StackSlotData::new(
                                StackSlotKind::ExplicitSlot,
                                8,
                                8, // 8-byte alignment
                            ));
                            let stack_addr = builder.ins().stack_addr(I64, stack_slot, 0);

                            // Declare and call recv function with out parameter
                            let mut recv_sig = module.make_signature();
                            recv_sig.call_conv = CallConv::SystemV;
                            recv_sig.params.push(AbiParam::new(I64)); // Channel ID
                            recv_sig.params.push(AbiParam::new(I64)); // Out parameter pointer
                            recv_sig.returns.push(AbiParam::new(I32)); // Success/None flag

                            let recv_func_id = module.declare_function(recv_func_name, Linkage::Import, &recv_sig)
                                .map_err(CodegenError::ModuleError)?;
                            let recv_func_ref = module.declare_func_in_func(recv_func_id, builder.func);

                            let call = builder.ins().call(recv_func_ref, &[channel_id, stack_addr]);
                            let success = builder.inst_results(call)[0];

                            // Load the value from stack
                            let value = builder.ins().stack_load(value_type, stack_slot, 0);

                            // Return Option<T> - for now just return the packed result
                            // TODO: Properly construct Option enum
                            Ok(value)
                        } else {
                            // For bool and i32: result is directly returned
                            let mut recv_sig = module.make_signature();
                            recv_sig.call_conv = CallConv::SystemV;
                            recv_sig.params.push(AbiParam::new(I64)); // Channel ID
                            recv_sig.returns.push(AbiParam::new(I64)); // Packed result

                            let recv_func_id = module.declare_function(recv_func_name, Linkage::Import, &recv_sig)
                                .map_err(CodegenError::ModuleError)?;
                            let recv_func_ref = module.declare_func_in_func(recv_func_id, builder.func);

                            let call = builder.ins().call(recv_func_ref, &[channel_id]);
                            Ok(builder.inst_results(call)[0])
                        }
                    }
                    "close" => {
                        // Channel<T>.close() method
                        if !args.is_empty() {
                            return Err(CodegenError::UnsupportedFeature("close() method takes no arguments".to_string()));
                        }

                        // Generate the channel ID
                        let channel_id = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        // Declare and call the close function
                        let mut close_sig = module.make_signature();
                        close_sig.call_conv = CallConv::SystemV;
                        close_sig.params.push(AbiParam::new(I64)); // Channel ID

                        let close_func_id = module.declare_function("plat_channel_close", Linkage::Import, &close_sig)
                            .map_err(CodegenError::ModuleError)?;
                        let close_func_ref = module.declare_func_in_func(close_func_id, builder.func);

                        builder.ins().call(close_func_ref, &[channel_id]);

                        // Return Unit (0)
                        Ok(builder.ins().iconst(I32, 0))
                    }
                    "await" => {
                        // Task.await() method
                        if !args.is_empty() {
                            return Err(CodegenError::UnsupportedFeature("await() method takes no arguments".to_string()));
                        }

                        // Determine the inner type of the Task<T> from the object
                        let task_inner_type = if let Expression::Identifier { name, .. } = object.as_ref() {
                            if let Some(VariableType::Task(inner)) = variable_types.get(name) {
                                (**inner).clone()
                            } else {
                                // Fallback to Int32 if type not found or not a Task
                                VariableType::Int32
                            }
                        } else {
                            // For complex expressions, default to Int32
                            VariableType::Int32
                        };

                        // Generate the task handle value
                        let task_handle = Self::generate_expression_helper(builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                        // Get the appropriate await function name based on inner type
                        let await_func_name = Self::get_await_function_name(&task_inner_type);
                        let await_return_type = Self::variable_type_to_cranelift_type(&task_inner_type);

                        let await_func_id = if let Some(&func_id) = functions.get(await_func_name) {
                            func_id
                        } else {
                            // Declare the await function
                            let mut await_sig = module.make_signature();
                            await_sig.call_conv = CallConv::SystemV;
                            await_sig.params.push(AbiParam::new(I64)); // Task handle
                            await_sig.returns.push(AbiParam::new(await_return_type)); // Result value

                            let func_id = module.declare_function(await_func_name, Linkage::Import, &await_sig)
                                .map_err(CodegenError::ModuleError)?;
                            func_id
                        };

                        // Call await function
                        let await_func_ref = module.declare_func_in_func(await_func_id, builder.func);
                        let call = builder.ins().call(await_func_ref, &[task_handle]);
                        let result = builder.inst_results(call)[0];

                        Ok(result)
                    }
                    _ => Err(CodegenError::UnsupportedFeature(format!("Method '{}' not implemented", method)))
                    }
                }
            }
            Expression::EnumConstructor { enum_name, variant, args, .. } => {
                let discriminant = Self::variant_discriminant(enum_name, variant);

                if args.is_empty() {
                    // Unit variant - just the discriminant in high 32 bits
                    let disc_val = builder.ins().iconst(I64, discriminant as i64);
                    let disc_shifted = builder.ins().ishl_imm(disc_val, 32);
                    Ok(disc_shifted)
                } else if args.len() == 1 {
                    // Check if the argument is a pointer type (String, Array, etc.)
                    // that cannot be packed into 32 bits
                    let arg_val = Self::generate_expression_helper(builder, &args[0].value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    // Determine if we need heap allocation based on the argument type
                    let needs_heap = match &args[0].value {
                        Expression::Literal(Literal::String(_, _)) => true,
                        Expression::Literal(Literal::InterpolatedString(_, _)) => true,
                        Expression::Literal(Literal::Array(_, _)) => true,
                        Expression::Literal(Literal::Dict(_, _)) => true,
                        Expression::Literal(Literal::Set(_, _)) => true,
                        Expression::Identifier { name, .. } => {
                            matches!(variable_types.get(name), Some(VariableType::String) | Some(VariableType::Array(_)) | Some(VariableType::Dict) | Some(VariableType::Set) | Some(VariableType::Class(_)))
                        }
                        _ => false,
                    };

                    if needs_heap {
                        // Use heap allocation for pointer types
                        // Declare GC allocation function
                        let gc_alloc_name = "plat_gc_alloc";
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

                        // Allocate space for discriminant (4 bytes) + pointer (8 bytes)
                        let size_val = builder.ins().iconst(I64, 12);
                        let call_inst = builder.ins().call(gc_alloc_ref, &[size_val]);
                        let ptr = builder.inst_results(call_inst)[0];

                        // Store discriminant at offset 0
                        let disc_val = builder.ins().iconst(I32, discriminant as i64);
                        builder.ins().store(MemFlags::new(), disc_val, ptr, 0);

                        // Store pointer at offset 4
                        builder.ins().store(MemFlags::new(), arg_val, ptr, 4);

                        Ok(ptr)
                    } else {
                        // Pack discriminant and value
                        let disc_val = builder.ins().iconst(I64, discriminant as i64);
                        let disc_shifted = builder.ins().ishl_imm(disc_val, 32);
                        // Convert value to i64 based on type
                        let arg_type = builder.func.dfg.value_type(arg_val);
                        let arg_as_i64 = if arg_type == I64 {
                            arg_val
                        } else if arg_type == F64 {
                            // For floats, use bitcast to preserve bit pattern
                            builder.ins().bitcast(I64, MemFlags::new(), arg_val)
                        } else if arg_type == F32 {
                            // For F32, bitcast to i32 then extend
                            let as_i32 = builder.ins().bitcast(I32, MemFlags::new(), arg_val);
                            builder.ins().uextend(I64, as_i32)
                        } else {
                            // For integers smaller than i64, extend
                            builder.ins().uextend(I64, arg_val)
                        };
                        let packed = builder.ins().bor(disc_shifted, arg_as_i64);
                        Ok(packed)
                    }
                } else {
                    // Multiple fields - allocate struct on GC heap
                    // Layout: [discriminant:i32][field1][field2]...[fieldN]

                    // Declare GC allocation function
                    let gc_alloc_name = "plat_gc_alloc";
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

                    // Calculate size needed: discriminant (4 bytes) + args.len() * 4 bytes (assuming i32)
                    let total_size = 4 + args.len() * 4;
                    let size_val = builder.ins().iconst(I64, total_size as i64);

                    // Allocate memory
                    let call_inst = builder.ins().call(gc_alloc_ref, &[size_val]);
                    let ptr = builder.inst_results(call_inst)[0];

                    // Store discriminant at offset 0
                    let disc_val = builder.ins().iconst(I32, discriminant as i64);
                    builder.ins().store(MemFlags::new(), disc_val, ptr, 0);

                    // Store each field
                    for (i, arg) in args.iter().enumerate() {
                        let arg_val = Self::generate_expression_helper(builder, &arg.value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
                        let offset = 4 + (i * 4) as i32; // discriminant + field index * field_size
                        builder.ins().store(MemFlags::new(), arg_val, ptr, offset);
                    }

                    Ok(ptr)
                }
            }
            Expression::Match { value, arms, .. } => {
                let value_val = Self::generate_expression_helper(builder, value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                if arms.is_empty() {
                    return Err(CodegenError::UnsupportedFeature(
                        "Empty match expressions not supported".to_string()
                    ));
                }

                // For enum values, detect packed vs heap format at runtime
                let disc_i32 = {
                    // Try packed format first - discriminant in high 32 bits
                    let packed_disc = builder.ins().ushr_imm(value_val, 32);
                    let packed_disc_i32 = builder.ins().ireduce(I32, packed_disc);

                    // Improved heuristic: Heap pointers are aligned to 8-16 bytes
                    // Packed enums store discriminant (hash) in high bits, making them unaligned
                    // Check if value is 8-byte aligned: (value & 7) == 0
                    let seven = builder.ins().iconst(I64, 7);
                    let masked = builder.ins().band(value_val, seven);
                    let zero = builder.ins().iconst(I64, 0);
                    let is_aligned = builder.ins().icmp(
                        cranelift_codegen::ir::condcodes::IntCC::Equal,
                        masked,
                        zero
                    );

                    // Also check if it's in valid heap range (> 0x1000)
                    let min_heap = builder.ins().iconst(I64, 0x1000);
                    let in_heap_range = builder.ins().icmp(
                        cranelift_codegen::ir::condcodes::IntCC::UnsignedGreaterThan,
                        value_val,
                        min_heap
                    );

                    // use_heap = is_aligned AND in_heap_range
                    let use_heap = builder.ins().band(is_aligned, in_heap_range);

                    let packed_block = builder.create_block();
                    let heap_block = builder.create_block();
                    let done_block = builder.create_block();
                    builder.append_block_param(done_block, I32);
                    *variable_counter += 1; // Increment to avoid value number collisions

                    builder.ins().brif(use_heap, heap_block, &[], packed_block, &[]);

                    // Packed format: use extracted discriminant
                    builder.switch_to_block(packed_block);
                    builder.seal_block(packed_block);
                    builder.ins().jump(done_block, &[packed_disc_i32]);

                    // Heap format: load discriminant from memory
                    builder.switch_to_block(heap_block);
                    builder.seal_block(heap_block);
                    let heap_disc = builder.ins().load(I32, MemFlags::new(), value_val, 0);
                    builder.ins().jump(done_block, &[heap_disc]);

                    builder.switch_to_block(done_block);
                    builder.seal_block(done_block);

                    builder.block_params(done_block)[0]
                };

                // Determine the return type for the match expression early
                let match_return_type = Self::determine_match_return_type(arms, variable_types);
                let cont_param_type = match match_return_type {
                    VariableType::String | VariableType::Array(_) | VariableType::Enum(_) | VariableType::Class(_) | VariableType::Int64 => I64,
                    VariableType::Float64 => F64,
                    VariableType::Float32 => F32,
                    _ => I32,
                };

                // Create blocks for each arm and continuation
                let mut arm_blocks = Vec::new();
                for _ in 0..arms.len() {
                    arm_blocks.push(builder.create_block());
                }
                let cont_block = builder.create_block();
                builder.append_block_param(cont_block, cont_param_type);
                *variable_counter += 1; // Increment to avoid value number collisions

                // Generate cascade of conditional branches
                let initial_block = builder.current_block().unwrap();
                let mut current_block = initial_block;
                let mut sealed_blocks = Vec::new();

                for (i, arm) in arms.iter().enumerate() {
                    let arm_disc = if let Pattern::EnumVariant { variant, .. } = &arm.pattern {
                        Self::variant_discriminant("", variant)
                    } else {
                        return Err(CodegenError::UnsupportedFeature("Non-enum patterns not supported".to_string()));
                    };

                    if i == arms.len() - 1 {
                        // Last arm - unconditional jump (exhaustiveness guaranteed by HIR)
                        builder.ins().jump(arm_blocks[i], &[]);
                    } else {
                        // Check if discriminant matches this arm
                        let expected = builder.ins().iconst(I32, arm_disc as i64);
                        let is_match = builder.ins().icmp(cranelift_codegen::ir::condcodes::IntCC::Equal, disc_i32, expected);

                        // Create next comparison block for remaining arms
                        let next_block = builder.create_block();
                        builder.ins().brif(is_match, arm_blocks[i], &[], next_block, &[]);

                        // Switch to next comparison block
                        builder.switch_to_block(next_block);
                        // Only seal if it's not the initial block
                        if current_block != initial_block {
                            builder.seal_block(current_block);
                        }
                        sealed_blocks.push(current_block);
                        current_block = next_block;
                    }
                }

                // Generate code for each arm
                for (i, arm) in arms.iter().enumerate() {
                    builder.switch_to_block(arm_blocks[i]);
                    let mut arm_variables = variables.clone();
                    let mut arm_variable_types = variable_types.clone();

                    // Handle pattern bindings for this arm
                    if let Pattern::EnumVariant { bindings, .. } = &arm.pattern {
                        for (binding_idx, (binding_name, binding_type)) in bindings.iter().enumerate() {
                            if !binding_name.is_empty() {
                                // Determine the Cranelift type and VariableType based on the AST type
                                let (var_type, cranelift_type, is_string) = match binding_type {
                                    AstType::String(_) => (VariableType::String, I64, true),
                                    AstType::Int32(_) => (VariableType::Int32, I32, false),
                                    AstType::Int64(_) => (VariableType::Int64, I64, false),
                                    AstType::Bool(_) => (VariableType::Bool, I32, false),
                                    AstType::Float32(_) => (VariableType::Float32, F32, false),
                                    AstType::Float64(_) => (VariableType::Float64, F64, false),
                                    AstType::List(_, _) => (VariableType::Array(Box::new(VariableType::Int32)), I64, false),
                                    AstType::Dict(_, _, _) => (VariableType::Dict, I64, false),
                                    AstType::Set(_, _) => (VariableType::Set, I64, false),
                                    AstType::Named(name, _, _) => (VariableType::Class(name.clone()), I64, false),
                                    _ => (VariableType::Int32, I32, false), // Fallback for other types
                                };

                                // Use runtime detection to handle both packed and heap formats
                                // This is needed because FFI functions return heap pointers,
                                // while Plat functions return packed values
                                // Note: Int64, Float64, String, List, Dict, Set types cannot be packed,
                                // so they always use heap format (i64 pointers)
                                // Generic type parameters use runtime detection since they can be any type
                                let is_always_heap = is_string || matches!(binding_type,
                                    AstType::Int64(_) | AstType::Float64(_) |
                                    AstType::List(_, _) | AstType::Dict(_, _, _) | AstType::Set(_, _)
                                );
                                let field_val = if bindings.len() == 1 && !is_always_heap {
                                    // Single 32-bit field: detect format at runtime
                                    // Check if value is 8-byte aligned (heap pointer) or unaligned (packed enum)
                                    let seven = builder.ins().iconst(I64, 7);
                                    let masked = builder.ins().band(value_val, seven);
                                    let zero = builder.ins().iconst(I64, 0);
                                    let is_aligned = builder.ins().icmp(
                                        cranelift_codegen::ir::condcodes::IntCC::Equal,
                                        masked,
                                        zero
                                    );

                                    let min_heap = builder.ins().iconst(I64, 0x1000);
                                    let in_heap_range = builder.ins().icmp(
                                        cranelift_codegen::ir::condcodes::IntCC::UnsignedGreaterThan,
                                        value_val,
                                        min_heap
                                    );

                                    let use_heap = builder.ins().band(is_aligned, in_heap_range);

                                    // Create blocks for packed vs heap extraction
                                    let packed_extract = builder.create_block();
                                    let heap_extract = builder.create_block();
                                    let extract_done = builder.create_block();
                                    builder.append_block_param(extract_done, cranelift_type);
                                    *variable_counter += 1; // Increment to avoid value number collisions

                                    builder.ins().brif(use_heap, heap_extract, &[], packed_extract, &[]);

                                    // Packed format: value in low 32 bits (for primitives)
                                    builder.switch_to_block(packed_extract);
                                    builder.seal_block(packed_extract);
                                    let packed_val = if cranelift_type == I32 {
                                        builder.ins().ireduce(I32, value_val)
                                    } else {
                                        value_val // Already I64 or other type
                                    };
                                    builder.ins().jump(extract_done, &[packed_val]);

                                    // Heap format: load from offset (4 or 8 depending on type)
                                    builder.switch_to_block(heap_extract);
                                    builder.seal_block(heap_extract);
                                    // 8-byte types (Int64, Float64, String) start at offset 8, 4-byte types at offset 4
                                    let offset = match binding_type {
                                        AstType::Int64(_) | AstType::Float64(_) | AstType::String(_) => 8,
                                        _ => 4,
                                    };
                                    let heap_val = builder.ins().load(cranelift_type, MemFlags::new(), value_val, offset);
                                    builder.ins().jump(extract_done, &[heap_val]);

                                    // Done block
                                    builder.switch_to_block(extract_done);
                                    builder.seal_block(extract_done);
                                    builder.block_params(extract_done)[0]
                                } else {
                                    // Multi-field, string, or Int64/Float64: always use heap format
                                    // For single-field Int64/Float64: value_val is a heap pointer, load at offset 8
                                    // For multi-field: calculate offset based on field index and size
                                    if bindings.len() == 1 {
                                        // Single field, must be heap format (Int64/Float64/String)
                                        let offset = 8; // All 8-byte types start at offset 8
                                        builder.ins().load(cranelift_type, MemFlags::new(), value_val, offset)
                                    } else {
                                        // Multi-field: calculate field size and offset
                                        let field_size = match binding_type {
                                            AstType::Int64(_) | AstType::Float64(_) | AstType::String(_) => 8,
                                            _ => 4,
                                        };

                                        let base_offset = if field_size == 8 { 8 } else { 4 };
                                        let offset = base_offset + (binding_idx * field_size) as i32;
                                        builder.ins().load(cranelift_type, MemFlags::new(), value_val, offset)
                                    }
                                };

                                let var = Variable::from_u32(*variable_counter);
                                *variable_counter += 1;
                                builder.declare_var(var, cranelift_type);
                                builder.def_var(var, field_val);
                                arm_variables.insert(binding_name.clone(), var);
                                arm_variable_types.insert(binding_name.clone(), var_type);
                            }
                        }
                    }

                    let arm_result = Self::generate_expression_helper(builder, &arm.body, &arm_variables, &arm_variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                    // Only jump to continuation block if the arm didn't terminate the block (e.g., with a return statement)
                    // Check if the current block's last instruction is a terminator
                    let block_has_terminator = if let Some(current) = builder.current_block() {
                        // Check if the last instruction in the block is a terminator (return, jump, br, etc.)
                        if let Some(last_inst) = builder.func.layout.last_inst(current) {
                            builder.func.dfg.insts[last_inst].opcode().is_terminator()
                        } else {
                            false
                        }
                    } else {
                        true // No current block means it's terminated
                    };

                    if !block_has_terminator {
                        // Convert arm result to match the expected continuation block type
                        let converted_result = {
                            let arm_result_type = builder.func.dfg.value_type(arm_result);
                            if arm_result_type != cont_param_type {
                                // Convert between types if needed
                                match (arm_result_type, cont_param_type) {
                                    (I64, I32) => builder.ins().ireduce(I32, arm_result),
                                    (I32, I64) => builder.ins().uextend(I64, arm_result),
                                    _ => arm_result, // Same type or unsupported conversion
                                }
                            } else {
                                arm_result
                            }
                        };

                        builder.ins().jump(cont_block, &[converted_result]);
                    }
                }

                // Continuation block
                builder.switch_to_block(cont_block);

                // Seal all blocks including the continuation block
                // We seal cont_block immediately to prevent Cranelift from adding extra parameters
                // for SSA values that cross the match expression. This is different from loops
                // where we need to leave it unsealed for proper flow control.
                for arm_block in arm_blocks {
                    builder.seal_block(arm_block);
                }
                builder.seal_block(cont_block);

                // Seal the last comparison block if it hasn't been sealed yet
                // and if it's not the initial block (which may be sealed elsewhere)
                if arms.len() > 1 && current_block != initial_block && !sealed_blocks.contains(&current_block) {
                    builder.seal_block(current_block);
                }

                // Get the match result from block parameters
                let result = builder.block_params(cont_block)[0];
                Ok(result)
            }
            Expression::Try { expression, .. } => {
                // Generate code for the expression
                let expr_val = Self::generate_expression_helper(builder, expression, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;

                // The ? operator desugars to:
                // match expr {
                //     Option::Some(x) -> x,
                //     Option::None -> return Option::None,
                //     Result::Ok(x) -> x,
                //     Result::Err(e) -> return Result::Err(e),
                // }

                // Extract discriminant using runtime format detection (like match expression)
                let disc_i32 = {
                    // Try packed format first - discriminant in high 32 bits
                    let packed_disc = builder.ins().ushr_imm(expr_val, 32);
                    let packed_disc_i32 = builder.ins().ireduce(I32, packed_disc);

                    // Check if value is 8-byte aligned (heap pointer) or unaligned (packed enum)
                    let seven = builder.ins().iconst(I64, 7);
                    let masked = builder.ins().band(expr_val, seven);
                    let zero = builder.ins().iconst(I64, 0);
                    let is_aligned = builder.ins().icmp(
                        cranelift_codegen::ir::condcodes::IntCC::Equal,
                        masked,
                        zero
                    );

                    let min_heap = builder.ins().iconst(I64, 0x1000);
                    let in_heap_range = builder.ins().icmp(
                        cranelift_codegen::ir::condcodes::IntCC::UnsignedGreaterThan,
                        expr_val,
                        min_heap
                    );

                    let use_heap = builder.ins().band(is_aligned, in_heap_range);

                    let packed_block = builder.create_block();
                    let heap_block = builder.create_block();
                    let done_block = builder.create_block();
                    builder.append_block_param(done_block, I32);
                    *variable_counter += 1; // Increment to avoid value number collisions

                    builder.ins().brif(use_heap, heap_block, &[], packed_block, &[]);

                    // Packed format: use extracted discriminant
                    builder.switch_to_block(packed_block);
                    builder.seal_block(packed_block);
                    builder.ins().jump(done_block, &[packed_disc_i32]);

                    // Heap format: load discriminant from memory
                    builder.switch_to_block(heap_block);
                    builder.seal_block(heap_block);
                    let heap_disc = builder.ins().load(I32, MemFlags::new(), expr_val, 0);
                    builder.ins().jump(done_block, &[heap_disc]);

                    builder.switch_to_block(done_block);
                    builder.seal_block(done_block);

                    builder.block_params(done_block)[0]
                };

                // Compute discriminants
                let ok_disc = Self::variant_discriminant("Result", "Ok");
                let some_disc = Self::variant_discriminant("Option", "Some");

                // Check if it matches either success discriminant
                let ok_const = builder.ins().iconst(I32, ok_disc as i64);
                let some_const = builder.ins().iconst(I32, some_disc as i64);
                let is_ok = builder.ins().icmp(IntCC::Equal, disc_i32, ok_const);
                let is_some = builder.ins().icmp(IntCC::Equal, disc_i32, some_const);
                let is_success = builder.ins().bor(is_ok, is_some);

                // Create blocks for success and error paths
                let success_block = builder.create_block();
                let error_block = builder.create_block();

                // Branch: if success, go to success_block; otherwise error_block
                builder.ins().brif(is_success, success_block, &[], error_block, &[]);

                // Success block: extract the value using runtime format detection
                builder.switch_to_block(success_block);
                builder.seal_block(success_block);

                // Detect format again and extract value accordingly
                let seven2 = builder.ins().iconst(I64, 7);
                let masked2 = builder.ins().band(expr_val, seven2);
                let zero2 = builder.ins().iconst(I64, 0);
                let is_aligned2 = builder.ins().icmp(
                    cranelift_codegen::ir::condcodes::IntCC::Equal,
                    masked2,
                    zero2
                );

                let min_heap2 = builder.ins().iconst(I64, 0x1000);
                let in_heap_range2 = builder.ins().icmp(
                    cranelift_codegen::ir::condcodes::IntCC::UnsignedGreaterThan,
                    expr_val,
                    min_heap2
                );

                let use_heap2 = builder.ins().band(is_aligned2, in_heap_range2);

                let packed_extract = builder.create_block();
                let heap_extract = builder.create_block();
                let extract_done = builder.create_block();
                builder.append_block_param(extract_done, I32);
                *variable_counter += 1; // Increment to avoid value number collisions

                builder.ins().brif(use_heap2, heap_extract, &[], packed_extract, &[]);

                // Packed format: value in low 32 bits
                builder.switch_to_block(packed_extract);
                builder.seal_block(packed_extract);
                let packed_val = builder.ins().ireduce(I32, expr_val);
                builder.ins().jump(extract_done, &[packed_val]);

                // Heap format: load from offset 4 (after discriminant)
                builder.switch_to_block(heap_extract);
                builder.seal_block(heap_extract);
                let heap_val = builder.ins().load(I32, MemFlags::new(), expr_val, 4);
                builder.ins().jump(extract_done, &[heap_val]);

                // Done block
                builder.switch_to_block(extract_done);
                builder.seal_block(extract_done);
                let success_val = builder.block_params(extract_done)[0];

                // Create a continuation block to merge the success path
                let cont_block = builder.create_block();
                builder.append_block_param(cont_block, I32);
                *variable_counter += 1; // Increment to avoid value number collisions
                builder.ins().jump(cont_block, &[success_val]);

                // Error block: return the enum value as-is
                builder.switch_to_block(error_block);
                builder.seal_block(error_block);
                // Just return the original enum value (which contains None or Err)
                // The return type should be i64 for enums
                builder.ins().return_(&[expr_val]);

                // Continuation block (only reached from success path)
                builder.switch_to_block(cont_block);
                builder.seal_block(cont_block);

                let result = builder.block_params(cont_block)[0];
                Ok(result)
            }
            Expression::MemberAccess { object, member, .. } => {
                // Generate code for reading a field from a class instance
                // Use direct memory loads at computed offsets

                // First, evaluate the object expression to get the class pointer
                let object_val = Self::generate_expression_helper(
                    builder, object, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type
            )?;

                // Determine class name from the object type
                let class_name = Self::get_class_name(object, variable_types)
                    .ok_or_else(|| CodegenError::UnsupportedFeature(
                        format!("Cannot determine class type for member access")
                    ))?;

                // Look up field offset and type from class metadata
                let (offset, field_type) = Self::get_field_info_static(class_metadata, &class_name, member)?;

                // Load the value from the computed offset
                let field_value = builder.ins().load(field_type, MemFlags::new(), object_val, offset);

                Ok(field_value)
            }
            Expression::ConstructorCall { class_name, args, .. } => {
                // Call the init method to create and initialize a new class instance
                // Resolve the class name (handles qualified names like collections::Int64Stack)
                let resolved_class_name = Self::resolve_class_name(class_metadata, class_name)
                    .ok_or_else(|| CodegenError::UnsupportedFeature(
                        format!("Unknown class '{}' in constructor", class_name)
                    ))?;

                // Construct the mangled init method name
                let init_method_name = format!("{}__init", resolved_class_name);

                // Check if the init function exists in the functions map
                // If not, we need to declare it dynamically
                let init_func_id = if let Some(&func_id) = functions.get(&init_method_name) {
                    func_id
                } else {
                    // Declare the init function dynamically
                    // Look up init method signature from symbol table if available
                    if let Some(st) = symbol_table {
                        if let Some(plat_hir::Symbol::Class(class_info)) = st.global_symbols.get(resolved_class_name) {
                            if let Some(init_sig) = class_info.methods.get("init") {
                                // Create the function signature for the init method
                                let mut sig = module.make_signature();
                                sig.call_conv = CallConv::SystemV;

                                // Add parameters from init signature
                                for (_param_name, param_type) in &init_sig.params {
                                    let cranelift_type = Self::hir_type_to_cranelift(param_type);
                                    sig.params.push(AbiParam::new(cranelift_type));
                                }

                                // Init methods return a pointer to the class instance
                                sig.returns.push(AbiParam::new(I64));

                                // Declare the init function
                                let func_id = module.declare_function(&init_method_name, Linkage::Import, &sig)
                                    .map_err(CodegenError::ModuleError)?;
                                func_id
                            } else {
                                return Err(CodegenError::UnsupportedFeature(
                                    format!("Class '{}' has no init method", class_name)
                                ));
                            }
                        } else {
                            return Err(CodegenError::UnsupportedFeature(
                                format!("Unknown class '{}' in constructor", class_name)
                            ));
                        }
                    } else {
                        return Err(CodegenError::UnsupportedFeature(
                            "Symbol table not available for constructor call".to_string()
                        ));
                    }
                };

                // Get function reference in current function
                let init_func_ref = module.declare_func_in_func(init_func_id, builder.func);

                // Generate argument values in the order they appear in args
                let mut arg_values = Vec::new();
                for arg in args {
                    let arg_val = Self::generate_expression_helper(
                        builder, &arg.value, variables, variable_types, functions, module,
                        string_counter, variable_counter, class_metadata, test_mode,
                        symbol_table, call_site_type_args, current_specialized_context,
                        type_aliases, function_name, function_return_type
                    )?;
                    arg_values.push(arg_val);
                }

                // Call the init function
                let call = builder.ins().call(init_func_ref, &arg_values);
                let result = builder.inst_results(call)[0];

                eprintln!("DEBUG ConstructorCall: Calling init method '{}' for class '{}'",
                         init_method_name, class_name);

                // Return the initialized class instance
                Ok(result)
            }
            Expression::Self_ { .. } => {
                // Look up 'self' in the variables map
                if let Some(&self_var) = variables.get("self") {
                    Ok(builder.use_var(self_var))
                } else {
                    Err(CodegenError::UndefinedVariable("self".to_string()))
                }
            }
            Expression::Block(block) => {
                // Block expressions: execute statements and return the last value
                if block.statements.is_empty() {
                    // Empty block: return unit (0)
                    Ok(builder.ins().iconst(I32, 0))
                } else {
                    // Create a dummy value BEFORE generating any statements
                    // This ensures we have a value to return even if statements generate terminators
                    let dummy_value = builder.ins().iconst(I32, 0);

                    // Create mutable copies for block scope
                    let mut block_variables = variables.clone();
                    let mut block_variable_types = variable_types.clone();

                    // Execute all statements in the block
                    let mut has_return = false;
                    for statement in &block.statements {
                        has_return |= Self::generate_statement_helper(
                            builder,
                            statement,
                            &mut block_variables,
                            &mut block_variable_types,
                            variable_counter,
                            functions,
                            module,
                            string_counter,
                            class_metadata,
                            type_aliases,
                            function_name,
                            function_return_type,
                            test_mode,
                            symbol_table,
                            call_site_type_args,
                            current_specialized_context
                        )?;

                        // If a statement returned early, stop processing
                        if has_return {
                            break;
                        }
                    }

                    // Return the dummy value (will be ignored if block contained a return)
                    Ok(dummy_value)
                }
            }
            Expression::If { condition, then_branch, else_branch, .. } => {
                // Create blocks for the branches
                let then_block = builder.create_block();
                let else_block = builder.create_block();
                let cont_block = builder.create_block();

                // Evaluate condition
                let cond_val = Self::generate_expression_helper(
                    builder, condition, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type
            )?;

                // Convert i32 bool to i8 for conditional branch
                let cond_bool = builder.ins().icmp_imm(IntCC::NotEqual, cond_val, 0);

                // Branch based on condition
                builder.ins().brif(cond_bool, then_block, &[], else_block, &[]);

                // Generate then branch
                builder.switch_to_block(then_block);
                builder.seal_block(then_block);
                let then_val = Self::generate_expression_helper(
                    builder, then_branch, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type
            )?;
                builder.ins().jump(cont_block, &[then_val]);

                // Get the result type from the then branch
                let result_type = builder.func.dfg.value_type(then_val);

                // Generate else branch (or default to unit value)
                builder.switch_to_block(else_block);
                builder.seal_block(else_block);
                let else_val = if let Some(else_expr) = else_branch {
                    Self::generate_expression_helper(
                        builder, else_expr, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type
            )?
                } else {
                    // If no else branch, default to 0 with the correct type
                    builder.ins().iconst(result_type, 0)
                };
                builder.ins().jump(cont_block, &[else_val]);

                // Continue block - add parameter for the result using the inferred type
                builder.switch_to_block(cont_block);
                builder.append_block_param(cont_block, result_type);
                *variable_counter += 1; // Increment to avoid value number collisions
                builder.seal_block(cont_block);

                let result = builder.block_params(cont_block)[0];
                Ok(result)
            }
            Expression::Cast { value, target_type, .. } => {
                // Generate the value to cast
                let value_val = Self::generate_expression_helper(
                    builder, value, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type
            )?;

                // Determine source type
                let source_type = Self::infer_expression_type(value, variable_types);

                // Perform the cast based on source and target types
                let result = match (&source_type, target_type) {
                    // Float to int conversions (truncate towards zero)
                    (VariableType::Float8 | VariableType::Float16 | VariableType::Float32, AstType::Int8(_)) => {
                        builder.ins().fcvt_to_sint(I8, value_val)
                    }
                    (VariableType::Float8 | VariableType::Float16 | VariableType::Float32, AstType::Int16(_)) => {
                        builder.ins().fcvt_to_sint(I16, value_val)
                    }
                    (VariableType::Float8 | VariableType::Float16 | VariableType::Float32, AstType::Int32(_)) => {
                        builder.ins().fcvt_to_sint(I32, value_val)
                    }
                    (VariableType::Float8 | VariableType::Float16 | VariableType::Float32, AstType::Int64(_)) => {
                        builder.ins().fcvt_to_sint(I64, value_val)
                    }
                    (VariableType::Float64, AstType::Int8(_)) => {
                        builder.ins().fcvt_to_sint(I8, value_val)
                    }
                    (VariableType::Float64, AstType::Int16(_)) => {
                        builder.ins().fcvt_to_sint(I16, value_val)
                    }
                    (VariableType::Float64, AstType::Int32(_)) => {
                        builder.ins().fcvt_to_sint(I32, value_val)
                    }
                    (VariableType::Float64, AstType::Int64(_)) => {
                        builder.ins().fcvt_to_sint(I64, value_val)
                    }

                    // Int to float conversions
                    (VariableType::Int8 | VariableType::Int16 | VariableType::Int32 | VariableType::Int64, AstType::Float8(_) | AstType::Float16(_) | AstType::Float32(_)) => {
                        builder.ins().fcvt_from_sint(F32, value_val)
                    }
                    (VariableType::Int8 | VariableType::Int16 | VariableType::Int32 | VariableType::Int64, AstType::Float64(_)) => {
                        builder.ins().fcvt_from_sint(F64, value_val)
                    }

                    // Int to int conversions (with wrapping for overflow)
                    (VariableType::Int8, AstType::Int8(_)) => value_val,
                    (VariableType::Int8, AstType::Int16(_)) => builder.ins().sextend(I16, value_val),
                    (VariableType::Int8, AstType::Int32(_)) => builder.ins().sextend(I32, value_val),
                    (VariableType::Int8, AstType::Int64(_)) => builder.ins().sextend(I64, value_val),
                    (VariableType::Int16, AstType::Int8(_)) => builder.ins().ireduce(I8, value_val),
                    (VariableType::Int16, AstType::Int16(_)) => value_val,
                    (VariableType::Int16, AstType::Int32(_)) => builder.ins().sextend(I32, value_val),
                    (VariableType::Int16, AstType::Int64(_)) => builder.ins().sextend(I64, value_val),
                    (VariableType::Int32, AstType::Int8(_)) => builder.ins().ireduce(I8, value_val),
                    (VariableType::Int32, AstType::Int16(_)) => builder.ins().ireduce(I16, value_val),
                    (VariableType::Int32, AstType::Int32(_)) => value_val,
                    (VariableType::Int32, AstType::Int64(_)) => builder.ins().sextend(I64, value_val),
                    (VariableType::Int64, AstType::Int8(_)) => builder.ins().ireduce(I8, value_val),
                    (VariableType::Int64, AstType::Int16(_)) => builder.ins().ireduce(I16, value_val),
                    (VariableType::Int64, AstType::Int32(_)) => builder.ins().ireduce(I32, value_val),
                    (VariableType::Int64, AstType::Int64(_)) => value_val,

                    // Float to float conversions
                    (VariableType::Float8 | VariableType::Float16 | VariableType::Float32, AstType::Float64(_)) => {
                        builder.ins().fpromote(F64, value_val)
                    }
                    (VariableType::Float64, AstType::Float8(_) | AstType::Float16(_) | AstType::Float32(_)) => {
                        builder.ins().fdemote(F32, value_val)
                    }

                    // Same type (no-op, but we still return the value)
                    _ => value_val
                };

                Ok(result)
            }
            Expression::Spawn { body, .. } => {
                // Detect captured variables (variables from outer scope used in spawn body)
                let mut captured_vars = Vec::new();
                let empty_locals = HashMap::new();  // Spawn body starts with no local variables
                Self::find_captured_variables(body, &empty_locals, &mut captured_vars);

                // Filter captured_vars to only include those that exist in outer scope
                captured_vars.retain(|name| variable_types.contains_key(name));

                // Infer the return type of the spawn closure
                // For spawn blocks, we need to properly resolve function call return types
                // TODO: Symbol table is currently not available here - needs to be passed through call chain
                let closure_return_type = if let Expression::Block(block) = body.as_ref() {
                    Self::infer_spawn_block_return_type(block, variable_types, symbol_table)
                } else {
                    Self::infer_spawn_expression_type(body, variable_types, symbol_table)
                };

                // Create a unique closure function name
                let closure_name = format!("__spawn_closure_{}", string_counter);
                *string_counter += 1;

                // Create the closure function signature with the inferred return type
                let cranelift_return_type = Self::variable_type_to_cranelift_type(&closure_return_type);
                let mut sig = module.make_signature();
                sig.call_conv = CallConv::SystemV;

                // If there are captures, add context pointer parameter
                let has_captures = !captured_vars.is_empty();
                if has_captures {
                    sig.params.push(AbiParam::new(I64)); // Context pointer
                }
                sig.returns.push(AbiParam::new(cranelift_return_type));

                // Convert VariableType to AstType for statement generation
                let return_ast_type = match &closure_return_type {
                    VariableType::Bool => AstType::Bool(Span::new(0, 0)),
                    VariableType::Int32 => AstType::Int32(Span::new(0, 0)),
                    VariableType::Int64 => AstType::Int64(Span::new(0, 0)),
                    VariableType::Float32 => AstType::Float32(Span::new(0, 0)),
                    VariableType::Float64 => AstType::Float64(Span::new(0, 0)),
                    VariableType::String => AstType::String(Span::new(0, 0)),
                    VariableType::Array(elem_type) => {
                        // Convert inner VariableType to AstType
                        let ast_elem_type = match elem_type.as_ref() {
                            VariableType::Int32 => AstType::Int32(Span::new(0, 0)),
                            VariableType::Int64 => AstType::Int64(Span::new(0, 0)),
                            VariableType::Bool => AstType::Bool(Span::new(0, 0)),
                            VariableType::String => AstType::String(Span::new(0, 0)),
                            _ => AstType::Int64(Span::new(0, 0)), // Default for unsupported element types
                        };
                        AstType::List(Box::new(ast_elem_type), Span::new(0, 0))
                    }
                    VariableType::Dict => AstType::Dict(Box::new(AstType::String(Span::new(0, 0))), Box::new(AstType::Int64(Span::new(0, 0))), Span::new(0, 0)),
                    VariableType::Set => AstType::Set(Box::new(AstType::Int64(Span::new(0, 0))), Span::new(0, 0)),
                    VariableType::Class(name) => AstType::Named(name.clone(), vec![], Span::new(0, 0)),
                    VariableType::Enum(name) => AstType::Named(name.clone(), vec![], Span::new(0, 0)),
                    _ => AstType::Int64(Span::new(0, 0)), // Default fallback
                };

                // Allocate context struct if needed
                let ctx_ptr = if has_captures {
                    // Calculate total size needed for captured variables
                    let mut total_size = 0i64;
                    for var_name in &captured_vars {
                        if let Some(var_type) = variable_types.get(var_name) {
                            let type_size = Self::variable_type_to_cranelift_type(var_type);
                            total_size += type_size.bytes() as i64;
                        }
                    }

                    // Allocate memory for context (using malloc-like function)
                    let malloc_sig = {
                        let mut sig = module.make_signature();
                        sig.call_conv = CallConv::SystemV;
                        sig.params.push(AbiParam::new(I64)); // size
                        sig.returns.push(AbiParam::new(I64)); // pointer
                        sig
                    };
                    let malloc_id = module.declare_function("malloc", Linkage::Import, &malloc_sig)
                        .map_err(CodegenError::ModuleError)?;
                    let malloc_ref = module.declare_func_in_func(malloc_id, builder.func);

                    let size_val = builder.ins().iconst(I64, total_size);
                    let call = builder.ins().call(malloc_ref, &[size_val]);
                    let ptr = builder.inst_results(call)[0];

                    // Store captured values in the context
                    let mut offset = 0i32;
                    for var_name in &captured_vars {
                        if let Some(var) = variables.get(var_name) {
                            let val = builder.use_var(*var);
                            builder.ins().store(MemFlags::trusted(), val, ptr, offset);

                            if let Some(var_type) = variable_types.get(var_name) {
                                let type_size = Self::variable_type_to_cranelift_type(var_type);
                                offset += type_size.bytes() as i32;
                            }
                        }
                    }

                    Some(ptr)
                } else {
                    None
                };

                // Declare the closure function
                let closure_func_id = module.declare_function(&closure_name, Linkage::Local, &sig)
                    .map_err(CodegenError::ModuleError)?;

                // Generate the closure function body
                {
                    let mut ctx = module.make_context();
                    let mut fn_builder_ctx = FunctionBuilderContext::new();
                    ctx.func.signature = sig.clone();

                    let mut closure_builder = FunctionBuilder::new(&mut ctx.func, &mut fn_builder_ctx);
                    let entry_block = closure_builder.create_block();
                    closure_builder.switch_to_block(entry_block);

                    // If there are captures, append block parameter for context
                    let ctx_param = if has_captures {
                        Some(closure_builder.append_block_param(entry_block, I64))
                    } else {
                        None
                    };

                    closure_builder.seal_block(entry_block);

                    // Generate the body
                    let mut closure_variables = HashMap::new();
                    let mut closure_variable_types = HashMap::new();
                    let mut closure_variable_counter = 0;

                    // Extract captured variables from context
                    if let Some(ctx_val) = ctx_param {
                        let mut offset = 0i32;
                        for var_name in &captured_vars {
                            if let Some(var_type) = variable_types.get(var_name) {
                                let cranelift_type = Self::variable_type_to_cranelift_type(var_type);
                                let loaded_val = closure_builder.ins().load(cranelift_type, MemFlags::trusted(), ctx_val, offset);

                                let var = Variable::from_u32(closure_variable_counter);
                                closure_variable_counter += 1;
                                closure_builder.declare_var(var, cranelift_type);
                                closure_builder.def_var(var, loaded_val);
                                closure_variables.insert(var_name.clone(), var);
                                closure_variable_types.insert(var_name.clone(), var_type.clone());

                                offset += cranelift_type.bytes() as i32;
                            }
                        }
                    }

                    // Special handling for Block expressions (the common case for spawn blocks)
                    if let Expression::Block(block) = body.as_ref() {
                        // Generate statements in the block
                        let empty_type_aliases = HashMap::new(); // No type aliases in closure scope
                        let mut has_return = false;
                        for stmt in &block.statements {
                            has_return |= Self::generate_statement_helper(
                                &mut closure_builder,
                                stmt,
                                &mut closure_variables,
                                &mut closure_variable_types,
                                &mut closure_variable_counter,
                                functions,
                                module,
                                string_counter,
                                class_metadata,
                                &empty_type_aliases,
                                &closure_name,
                                &Some(return_ast_type.clone()),
                                test_mode, symbol_table, call_site_type_args, current_specialized_context
            )?;
                        }

                        // If the block didn't have a return, add a default return
                        if !has_return {
                            let default_val = match cranelift_return_type {
                                I32 => closure_builder.ins().iconst(I32, 0),
                                I64 => closure_builder.ins().iconst(I64, 0),
                                F32 => closure_builder.ins().f32const(0.0),
                                F64 => closure_builder.ins().f64const(0.0),
                                _ => closure_builder.ins().iconst(I64, 0),
                            };
                            closure_builder.ins().return_(&[default_val]);
                        }
                    } else {
                        // For non-block expressions, generate as expression
                        let result_val = Self::generate_expression_helper(
                            &mut closure_builder,
                            body,
                            &closure_variables,
                            &closure_variable_types,
                            functions,
                            module,
                            string_counter,
                            &mut closure_variable_counter,
                            class_metadata,
                            test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type
            )?;

                        closure_builder.ins().return_(&[result_val]);
                    }

                    // Finalize the closure function
                    closure_builder.finalize();

                    module.define_function(closure_func_id, &mut ctx)
                        .map_err(CodegenError::ModuleError)?;
                }

                // Get the appropriate spawn function name based on return type and captures
                let spawn_func_name = if has_captures {
                    match closure_return_type {
                        VariableType::Bool => "plat_spawn_task_bool_ctx",
                        VariableType::Int32 => "plat_spawn_task_i32_ctx",
                        VariableType::Int64 => "plat_spawn_task_i64_ctx",
                        VariableType::Float32 => "plat_spawn_task_f32_ctx",
                        VariableType::Float64 => "plat_spawn_task_f64_ctx",
                        VariableType::String => "plat_spawn_task_string_ctx",
                        VariableType::Array(_) => "plat_spawn_task_ptr_ctx",
                        VariableType::Dict => "plat_spawn_task_ptr_ctx",
                        VariableType::Set => "plat_spawn_task_ptr_ctx",
                        VariableType::Class(_) => "plat_spawn_task_ptr_ctx",
                        VariableType::Enum(_) => "plat_spawn_task_ptr_ctx",
                        _ => "plat_spawn_task_i64_ctx", // Default fallback
                    }
                } else {
                    Self::get_spawn_function_name(&closure_return_type)
                };

                let spawn_func_id = if let Some(&func_id) = functions.get(spawn_func_name) {
                    func_id
                } else {
                    // Declare the spawn function
                    let mut spawn_sig = module.make_signature();
                    spawn_sig.call_conv = CallConv::SystemV;
                    spawn_sig.params.push(AbiParam::new(I64)); // Function pointer
                    if has_captures {
                        spawn_sig.params.push(AbiParam::new(I64)); // Context pointer
                    }
                    spawn_sig.returns.push(AbiParam::new(I64)); // Task handle

                    let func_id = module.declare_function(spawn_func_name, Linkage::Import, &spawn_sig)
                        .map_err(CodegenError::ModuleError)?;
                    func_id
                };

                // Get the closure function pointer
                let closure_func_ref = module.declare_func_in_func(closure_func_id, builder.func);
                let closure_ptr = builder.ins().func_addr(I64, closure_func_ref);

                // Call spawn function
                let spawn_func_ref = module.declare_func_in_func(spawn_func_id, builder.func);
                let spawn_args = if let Some(ctx) = ctx_ptr {
                    vec![closure_ptr, ctx]
                } else {
                    vec![closure_ptr]
                };
                let call = builder.ins().call(spawn_func_ref, &spawn_args);
                let task_handle = builder.inst_results(call)[0];

                Ok(task_handle)
            }
            _ => {
                // TODO: Implement any remaining expressions
                Err(CodegenError::UnsupportedFeature("Complex expressions not yet implemented".to_string()))
            }
        }
    }

    fn generate_typed_array_literal(
        builder: &mut FunctionBuilder,
        elements: &[Expression],
        expected_type: Option<&AstType>,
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
        if elements.is_empty() {
            // For empty arrays, determine type from annotation or default to i32
            let default_elem = AstType::Int32(Span::new(0, 0));
            let element_type = if let Some(AstType::List(element_type, _)) = expected_type {
                element_type.as_ref()
            } else {
                &default_elem // default
            };

            let function_name = match element_type {
                AstType::Bool(_) => "plat_array_create_bool",
                AstType::Int8(_) => "plat_array_create_i8",
                AstType::Int16(_) => "plat_array_create_i16",
                AstType::Int32(_) => "plat_array_create_i32",
                AstType::Int64(_) => "plat_array_create_i64",
                AstType::Float8(_) => "plat_array_create_f32", // Using f32 for 8-bit float
                AstType::Float16(_) => "plat_array_create_f32", // Using f32 for 16-bit float
                AstType::Float32(_) => "plat_array_create_f32",
                AstType::Float64(_) => "plat_array_create_f64",
                AstType::String(_) => "plat_array_create_string",
                AstType::Named(_, _, _) => "plat_array_create_class", // Custom class types
                _ => "plat_array_create_i32", // fallback for unknown types
            };

            let create_sig = {
                let mut sig = module.make_signature();
                sig.call_conv = CallConv::SystemV;
                sig.params.push(AbiParam::new(I64)); // elements pointer
                sig.params.push(AbiParam::new(I64)); // count
                sig.returns.push(AbiParam::new(I64)); // array pointer
                sig
            };

            let create_id = module.declare_function(function_name, Linkage::Import, &create_sig)
                .map_err(CodegenError::ModuleError)?;
            let create_ref = module.declare_func_in_func(create_id, builder.func);

            let count_val = builder.ins().iconst(I64, 0);
            let null_ptr = builder.ins().iconst(I64, 0);
            let call = builder.ins().call(create_ref, &[null_ptr, count_val]);
            let array_ptr = builder.inst_results(call)[0];
            return Ok(array_ptr);
        }

        // Determine element type from annotation or infer from first element
        let element_type_owned;
        let element_type = if let Some(AstType::List(element_type, _)) = expected_type {
            element_type.as_ref()
        } else {
            // Fallback to inference from first element
            element_type_owned = match &elements[0] {
                Expression::Literal(Literal::Bool(_, _)) => AstType::Bool(Span::new(0, 0)),
                Expression::Literal(Literal::String(_, _)) => AstType::String(Span::new(0, 0)),
                Expression::Literal(Literal::InterpolatedString(_, _)) => AstType::String(Span::new(0, 0)),
                Expression::Literal(Literal::Integer(value, _, _)) => {
                    if *value > i32::MAX as i64 || *value < i32::MIN as i64 {
                        AstType::Int64(Span::new(0, 0))
                    } else {
                        AstType::Int32(Span::new(0, 0))
                    }
                },
                _ => AstType::Int32(Span::new(0, 0)),
            };
            &element_type_owned
        };

        let (element_size, function_name) = match element_type {
            AstType::Bool(_) => (std::mem::size_of::<bool>(), "plat_array_create_bool"),
            AstType::Int8(_) => (1, "plat_array_create_i8"),
            AstType::Int16(_) => (2, "plat_array_create_i16"),
            AstType::Int32(_) => (std::mem::size_of::<i32>(), "plat_array_create_i32"),
            AstType::Int64(_) => (std::mem::size_of::<i64>(), "plat_array_create_i64"),
            AstType::Float8(_) => (std::mem::size_of::<f32>(), "plat_array_create_f32"), // Using f32 for 8-bit float
            AstType::Float16(_) => (std::mem::size_of::<f32>(), "plat_array_create_f32"), // Using f32 for 16-bit float
            AstType::Float32(_) => (std::mem::size_of::<f32>(), "plat_array_create_f32"),
            AstType::Float64(_) => (std::mem::size_of::<f64>(), "plat_array_create_f64"),
            AstType::String(_) => (std::mem::size_of::<*const u8>(), "plat_array_create_string"),
            AstType::Named(_, _, _) => (std::mem::size_of::<*const u8>(), "plat_array_create_class"), // Custom class pointers
            _ => (std::mem::size_of::<i32>(), "plat_array_create_i32"), // fallback
        };

        // Generate all element values
        let mut element_values = Vec::new();
        for element in elements {
            let element_val = Self::generate_expression_helper(builder, element, variables, variable_types, functions, module, string_counter, variable_counter, class_metadata, test_mode, symbol_table, call_site_type_args, current_specialized_context, type_aliases, function_name, function_return_type)?;
            element_values.push(element_val);
        }

        // Create array literal on stack temporarily
        let count = elements.len() as i64;
        let element_size_i64 = element_size as i64;
        let total_size = count * element_size_i64;

        // Allocate stack space for temporary array data
        let stack_slot = builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, total_size as u32, 8));

        // Store each element to the stack array
        for (i, &element_val) in element_values.iter().enumerate() {
            let offset = (i as i64) * element_size_i64;
            let addr = builder.ins().stack_addr(I64, stack_slot, offset as i32);
            builder.ins().store(MemFlags::new(), element_val, addr, 0);
        }

        // Get pointer to stack array data
        let stack_addr = builder.ins().stack_addr(I64, stack_slot, 0);

        // Declare type-specific plat_array_create function
        let create_sig = {
            let mut sig = module.make_signature();
            sig.call_conv = CallConv::SystemV;
            sig.params.push(AbiParam::new(I64)); // elements pointer
            sig.params.push(AbiParam::new(I64)); // count
            sig.returns.push(AbiParam::new(I64)); // array pointer
            sig
        };

        let create_id = module.declare_function(function_name, Linkage::Import, &create_sig)
            .map_err(CodegenError::ModuleError)?;
        let create_ref = module.declare_func_in_func(create_id, builder.func);

        // Call type-specific plat_array_create with stack data and count
        let count_val = builder.ins().iconst(I64, count);
        let call = builder.ins().call(create_ref, &[stack_addr, count_val]);
        let array_ptr = builder.inst_results(call)[0];

        Ok(array_ptr)
    }

    fn generate_literal(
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

    fn variant_discriminant(_enum_name: &str, variant_name: &str) -> u32 {
        // Simple hash function for variant discriminants
        // In a real implementation, this would be tracked per enum
        let mut hash = 0u32;
        for byte in variant_name.bytes() {
            hash = hash.wrapping_mul(31).wrapping_add(byte as u32);
        }
        // Ensure we use only the high 32 bits for discriminant
        hash
    }

    /// Check if a type is Result<Int*, E> or Option<Int*>
    fn is_result_or_option_with_int_return(ty: &AstType) -> bool {
        match ty {
            AstType::Named(name, type_params, _) if name == "Result" && type_params.len() >= 1 => {
                // Check if first type parameter is an integer type
                matches!(&type_params[0], AstType::Int8(_) | AstType::Int16(_) | AstType::Int32(_) | AstType::Int64(_))
            }
            AstType::Named(name, type_params, _) if name == "Option" && type_params.len() == 1 => {
                // Check if type parameter is an integer type
                matches!(&type_params[0], AstType::Int8(_) | AstType::Int16(_) | AstType::Int32(_) | AstType::Int64(_))
            }
            _ => false
        }
    }

    fn is_dict_type(expr: &Expression, variable_types: &HashMap<String, VariableType>) -> bool {
        match expr {
            Expression::Literal(Literal::Dict(_, _)) => true,
            Expression::Identifier { name, .. } => {
                // Look up variable type
                if let Some(var_type) = variable_types.get(name) {
                    matches!(var_type, VariableType::Dict)
                } else {
                    false
                }
            }
            _ => false
        }
    }

    fn get_dict_value_type(expr: &Expression, variable_types: &HashMap<String, VariableType>) -> u8 {
        // Import the constants from runtime
        const DICT_VALUE_TYPE_I32: u8 = 0;
        const DICT_VALUE_TYPE_I64: u8 = 1;
        const DICT_VALUE_TYPE_BOOL: u8 = 2;
        const DICT_VALUE_TYPE_STRING: u8 = 3;

        match expr {
            Expression::Literal(Literal::Integer(_, _, _)) => DICT_VALUE_TYPE_I32,
            Expression::Literal(Literal::String(_, _)) | Expression::Literal(Literal::InterpolatedString(_, _)) => DICT_VALUE_TYPE_STRING,
            Expression::Literal(Literal::Bool(_, _)) => DICT_VALUE_TYPE_BOOL,
            Expression::Identifier { name, .. } => {
                // Look up variable type
                if let Some(var_type) = variable_types.get(name) {
                    match var_type {
                        VariableType::Int8 | VariableType::Int16 | VariableType::Int32 => DICT_VALUE_TYPE_I32,
                        VariableType::Int64 => DICT_VALUE_TYPE_I64,
                        VariableType::Bool => DICT_VALUE_TYPE_BOOL,
                        VariableType::String => DICT_VALUE_TYPE_STRING,
                        _ => DICT_VALUE_TYPE_I64, // Default to i64
                    }
                } else {
                    DICT_VALUE_TYPE_I64 // Default
                }
            }
            _ => DICT_VALUE_TYPE_I64, // Default to i64
        }
    }

    fn is_set_type(expr: &Expression, variable_types: &HashMap<String, VariableType>, class_metadata: &HashMap<String, ClassMetadata>) -> bool {
        match expr {
            Expression::Literal(Literal::Set(_, _)) => true,
            Expression::Identifier { name, .. } => {
                // Look up variable type
                if let Some(var_type) = variable_types.get(name) {
                    matches!(var_type, VariableType::Set)
                } else {
                    false
                }
            }
            Expression::MemberAccess { object, member, .. } => {
                // For member access, look up the field type from class metadata
                if let Some(class_name) = Self::get_class_name(object, variable_types) {
                    if let Some(metadata) = class_metadata.get(&class_name) {
                        if let Some(field) = metadata.fields.iter().find(|f| &f.name == member) {
                            matches!(field.ty, AstType::Set(_, _))
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                } else {
                    false
                }
            }
            _ => false
        }
    }

    fn is_list_type(expr: &Expression, variable_types: &HashMap<String, VariableType>, class_metadata: &HashMap<String, ClassMetadata>) -> bool {
        match expr {
            Expression::Literal(Literal::Array(_, _)) => true,
            Expression::Identifier { name, .. } => {
                // Look up variable type
                if let Some(var_type) = variable_types.get(name) {
                    matches!(var_type, VariableType::Array(_))
                } else {
                    false
                }
            }
            Expression::MemberAccess { object, member, .. } => {
                // For member access, look up the field type from class metadata
                if let Some(class_name) = Self::get_class_name(object, variable_types) {
                    if let Ok((_offset, field_type)) = Self::get_field_info_static(class_metadata, &class_name, member) {
                        // Check if the field's Cranelift type is I64 (pointer) and it's a List based on AST type
                        // We need to check the actual field declaration to know if it's a List
                        if let Some(metadata) = class_metadata.get(&class_name) {
                            if let Some(field) = metadata.fields.iter().find(|f| &f.name == member) {
                                matches!(field.ty, AstType::List(_, _))
                            } else {
                                false
                            }
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                } else {
                    false
                }
            }
            _ => false
        }
    }

    fn is_class_type_with_metadata(expr: &Expression, variable_types: &HashMap<String, VariableType>, class_metadata: &HashMap<String, ClassMetadata>) -> bool {
        Self::get_class_name_with_metadata(expr, variable_types, class_metadata).is_some()
    }

    fn is_class_type(expr: &Expression, variable_types: &HashMap<String, VariableType>) -> bool {
        match expr {
            Expression::ConstructorCall { .. } => true,
            Expression::Self_ { .. } => {
                // self is always a class instance when it appears
                eprintln!("DEBUG is_class_type: Expression::Self_ => true");
                true
            }
            Expression::Identifier { name, .. } => {
                // Look up variable type
                if let Some(var_type) = variable_types.get(name) {
                    let is_class = matches!(var_type, VariableType::Class(_));
                    eprintln!("DEBUG is_class_type: name='{}', type={:?}, is_class={}", name, var_type, is_class);
                    is_class
                } else {
                    eprintln!("DEBUG is_class_type: name='{}' not found in variable_types", name);
                    false
                }
            }
            _ => false
        }
    }

    fn get_class_name(expr: &Expression, variable_types: &HashMap<String, VariableType>) -> Option<String> {
        match expr {
            Expression::ConstructorCall { class_name, .. } => Some(class_name.clone()),
            Expression::Identifier { name, .. } => {
                if let Some(VariableType::Class(class_name)) = variable_types.get(name) {
                    Some(class_name.clone())
                } else {
                    None
                }
            }
            Expression::Self_ { .. } => {
                // Look up 'self' in variable_types
                if let Some(VariableType::Class(class_name)) = variable_types.get("self") {
                    Some(class_name.clone())
                } else {
                    None
                }
            }
            _ => None
        }
    }

    fn get_class_name_with_metadata(expr: &Expression, variable_types: &HashMap<String, VariableType>, class_metadata: &HashMap<String, ClassMetadata>) -> Option<String> {
        match expr {
            Expression::ConstructorCall { class_name, .. } => Some(class_name.clone()),
            Expression::Identifier { name, .. } => {
                if let Some(VariableType::Class(class_name)) = variable_types.get(name) {
                    Some(class_name.clone())
                } else {
                    None
                }
            }
            Expression::Self_ { .. } => {
                // Look up 'self' in variable_types
                if let Some(VariableType::Class(class_name)) = variable_types.get("self") {
                    Some(class_name.clone())
                } else {
                    None
                }
            }
            Expression::MemberAccess { object, member, .. } => {
                // Get the class of the object
                let object_class = Self::get_class_name_with_metadata(object, variable_types, class_metadata)?;

                // Look up the field in that class's metadata
                let metadata = class_metadata.get(&object_class)?;
                let field = metadata.fields.iter().find(|f| &f.name == member)?;

                // Extract class name from field type if it's a Named type (classes use Named)
                match &field.ty {
                    AstType::Named(class_name, _, _) => Some(class_name.clone()),
                    _ => None
                }
            }
            _ => None
        }
    }

    fn get_set_value_type(expr: &Expression, variable_types: &HashMap<String, VariableType>) -> u8 {
        // Import the constants from runtime
        const SET_VALUE_TYPE_I32: u8 = 0;
        const SET_VALUE_TYPE_I64: u8 = 1;
        const SET_VALUE_TYPE_BOOL: u8 = 2;
        const SET_VALUE_TYPE_STRING: u8 = 3;

        match expr {
            Expression::Literal(Literal::Integer(_, _, _)) => SET_VALUE_TYPE_I32,
            Expression::Literal(Literal::String(_, _)) | Expression::Literal(Literal::InterpolatedString(_, _)) => SET_VALUE_TYPE_STRING,
            Expression::Literal(Literal::Bool(_, _)) => SET_VALUE_TYPE_BOOL,
            Expression::Identifier { name, .. } => {
                // Look up variable type
                if let Some(var_type) = variable_types.get(name) {
                    match var_type {
                        VariableType::Int8 | VariableType::Int16 | VariableType::Int32 => SET_VALUE_TYPE_I32,
                        VariableType::Int64 => SET_VALUE_TYPE_I64,
                        VariableType::Bool => SET_VALUE_TYPE_BOOL,
                        VariableType::String => SET_VALUE_TYPE_STRING,
                        _ => SET_VALUE_TYPE_I64, // Default to i64
                    }
                } else {
                    SET_VALUE_TYPE_I64 // Default
                }
            }
            _ => SET_VALUE_TYPE_I64, // Default to i64
        }
    }

    /// Check if a class inherits from a given base class (including transitive inheritance)
    fn class_inherits_from(class_name: &str, base_class: &str, class_metadata: &HashMap<String, ClassMetadata>) -> bool {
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

    /// Generate code for an Iterator<T>-based for loop
    #[allow(clippy::too_many_arguments)]
    fn generate_iterator_for_loop(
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

#[derive(Debug)]
pub enum CodegenError {
    ModuleError(ModuleError),
    ObjectEmitError(object::write::Error),
    UnsupportedTarget,
    IsaCreationFailed,
    UnsupportedFeature(String),
    UndefinedVariable(String),
    UndefinedFunction(String),
    SettingsError(cranelift_codegen::settings::SetError),
    AssertError(String),
}

impl From<cranelift_codegen::settings::SetError> for CodegenError {
    fn from(error: cranelift_codegen::settings::SetError) -> Self {
        CodegenError::SettingsError(error)
    }
}

impl std::fmt::Display for CodegenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CodegenError::ModuleError(e) => write!(f, "Module error: {}", e),
            CodegenError::ObjectEmitError(e) => write!(f, "Object emit error: {}", e),
            CodegenError::UnsupportedTarget => write!(f, "Unsupported target platform"),
            CodegenError::IsaCreationFailed => write!(f, "Failed to create ISA"),
            CodegenError::UnsupportedFeature(msg) => write!(f, "Unsupported feature: {}", msg),
            CodegenError::UndefinedVariable(name) => write!(f, "Undefined variable: {}", name),
            CodegenError::UndefinedFunction(name) => write!(f, "Undefined function: {}", name),
            CodegenError::SettingsError(e) => write!(f, "Settings error: {}", e),
            CodegenError::AssertError(msg) => write!(f, "Assert error: {}", msg),
        }
    }
}

impl std::error::Error for CodegenError {}
