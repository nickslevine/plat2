/// Cranelift-based code generation for the Plat language
/// Generates native machine code from the Plat AST

// Module declarations
mod type_conversions;
mod type_inference;
mod class_metadata;
mod literals;
mod loops;
mod generics;
mod functions;
mod statements;
mod expressions;

// Re-export public types
pub use class_metadata::{ClassField, ClassMetadata, VirtualMethod};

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
        class_metadata::find_method_implementation(class_name, method_name, functions, class_metadata)
    }

    /// Determine the variable type that a match expression returns
    fn determine_match_return_type(arms: &[MatchArm], variable_types: &HashMap<String, VariableType>) -> VariableType {
        type_inference::determine_match_return_type(arms, variable_types)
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
        type_conversions::variable_type_to_cranelift_type(var_type)
    }

    /// Resolve a type alias recursively
    fn resolve_type_alias(&self, ty: &AstType) -> AstType {
        type_conversions::resolve_type_alias_or_newtype(&self.type_aliases, &self.newtypes, ty)
    }

    /// Resolve both type aliases and newtypes to their underlying types
    fn resolve_type_alias_or_newtype(
        type_aliases: &HashMap<String, AstType>,
        newtypes: &HashMap<String, AstType>,
        ty: &AstType
    ) -> AstType {
        type_conversions::resolve_type_alias_or_newtype(type_aliases, newtypes, ty)
    }

    /// Static version of resolve_type_alias for use in helper methods
    fn resolve_type_alias_static(type_aliases: &HashMap<String, AstType>, ty: &AstType) -> AstType {
        type_conversions::resolve_type_alias_static(type_aliases, ty)
    }

    /// Convert an AST type to a Cranelift type (resolving aliases first)
    fn ast_type_to_cranelift(&self, ty: &AstType) -> Type {
        type_conversions::ast_type_to_cranelift(ty, &self.type_aliases, &self.newtypes)
    }

    /// Convert a HIR type to a Cranelift type
    fn hir_type_to_cranelift(ty: &HirType) -> Type {
        type_conversions::hir_type_to_cranelift(ty)
    }

    /// Convert an AST type to a VariableType
    fn ast_type_to_variable_type(&self, ast_type: &AstType) -> VariableType {
        type_conversions::ast_type_to_variable_type_static(&self.type_aliases, ast_type)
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
        type_conversions::ast_type_to_hir_type(ast_ty)
    }

    fn ast_type_to_variable_type_static(type_aliases: &HashMap<String, AstType>, ast_type: &AstType) -> VariableType {
        type_conversions::ast_type_to_variable_type_static(type_aliases, ast_type)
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
