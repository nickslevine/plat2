use plat_ast::*;
use plat_lexer::Span;
use std::collections::{HashMap, HashSet};

/// Information about a variable that can be inlined
#[derive(Debug, Clone)]
pub struct InlineableVariable {
    pub name: String,
    pub declaration_span: Span,
    pub value_span: Span,  // Span of the initializer expression
    pub value_text: String,  // Text of the initializer expression
    pub usage_spans: Vec<Span>,  // All places where this variable is used
    pub statement_span: Span,  // Entire let/var statement including semicolon
}

/// Finds variables that can be inlined (replaced with their initializer)
pub struct InlineVariableFinder {
    start_offset: usize,
    end_offset: usize,
    pub inlineable_variables: Vec<InlineableVariable>,
    current_scope_variables: HashMap<String, (Span, Span, String, Span)>,  // name -> (decl_span, value_span, value_text, stmt_span)
    variable_usages: HashMap<String, Vec<Span>>,  // name -> usage spans
    reassigned_variables: HashSet<String>,  // Variables that are reassigned (can't inline)
}

impl InlineVariableFinder {
    pub fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            inlineable_variables: Vec::new(),
            current_scope_variables: HashMap::new(),
            variable_usages: HashMap::new(),
            reassigned_variables: HashSet::new(),
        }
    }

    fn check_range(&self, span: &Span) -> bool {
        // Check if the span overlaps with the requested range
        span.start <= self.end_offset && span.end >= self.start_offset
    }

    pub fn visit_program(&mut self, program: &Program) {
        // First pass: collect variables and track reassignments
        for func in &program.functions {
            self.visit_function_for_declarations(func);
        }
        for class in &program.classes {
            for method in &class.methods {
                self.visit_function_for_declarations(method);
            }
        }
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                self.visit_function_for_declarations(func);
            }
        }
        for bench_block in &program.bench_blocks {
            for func in &bench_block.functions {
                self.visit_function_for_declarations(func);
            }
        }

        // Second pass: find variable usages
        for func in &program.functions {
            self.visit_function_for_usages(func);
        }
        for class in &program.classes {
            for method in &class.methods {
                self.visit_function_for_usages(method);
            }
        }
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                self.visit_function_for_usages(func);
            }
        }
        for bench_block in &program.bench_blocks {
            for func in &bench_block.functions {
                self.visit_function_for_usages(func);
            }
        }

        // Build list of inlineable variables
        for (name, (decl_span, value_span, value_text, stmt_span)) in &self.current_scope_variables {
            // Skip if variable is reassigned
            if self.reassigned_variables.contains(name) {
                continue;
            }

            // Skip if not in the requested range
            if !self.check_range(decl_span) {
                continue;
            }

            // Get usage spans
            let usage_spans = self.variable_usages.get(name).cloned().unwrap_or_default();

            // Only suggest inlining if variable is actually used
            if usage_spans.is_empty() {
                continue;
            }

            self.inlineable_variables.push(InlineableVariable {
                name: name.clone(),
                declaration_span: decl_span.clone(),
                value_span: value_span.clone(),
                value_text: value_text.clone(),
                usage_spans,
                statement_span: stmt_span.clone(),
            });
        }
    }

    fn visit_function_for_declarations(&mut self, func: &Function) {
        self.visit_block_for_declarations(&func.body);
    }

    fn visit_block_for_declarations(&mut self, block: &Block) {
        for stmt in &block.statements {
            self.visit_statement_for_declarations(stmt);
        }
    }

    fn visit_statement_for_declarations(&mut self, stmt: &Statement) {
        match stmt {
            Statement::Let { name, value, span, .. } | Statement::Var { name, value, span, .. } => {
                // Extract the value text from the source (we'll get it from the expression span)
                let value_text = self.expression_to_string(value);

                // Record this variable declaration
                // stmt_span should include the whole statement including semicolon
                // For now, we'll use the span we have (might not include semicolon)
                let value_span = self.get_expression_span(value);
                self.current_scope_variables.insert(
                    name.clone(),
                    (span.clone(), value_span, value_text, span.clone())
                );

                // Visit nested expressions for nested declarations
                self.visit_expression_for_declarations(value);
            }
            Statement::Expression(expr) => {
                // Check for assignments (which would mark variables as reassigned)
                if let Expression::Assignment { target, .. } = expr {
                    if let Expression::Identifier { name, .. } = &**target {
                        self.reassigned_variables.insert(name.clone());
                    }
                }
                self.visit_expression_for_declarations(expr);
            }
            Statement::Return { value, .. } => {
                if let Some(expr) = value {
                    self.visit_expression_for_declarations(expr);
                }
            }
            Statement::If { condition, then_branch, else_branch, .. } => {
                self.visit_expression_for_declarations(condition);
                self.visit_block_for_declarations(then_branch);
                if let Some(else_block) = else_branch {
                    self.visit_block_for_declarations(else_block);
                }
            }
            Statement::While { condition, body, .. } => {
                self.visit_expression_for_declarations(condition);
                self.visit_block_for_declarations(body);
            }
            Statement::For { iterable, body, .. } => {
                self.visit_expression_for_declarations(iterable);
                self.visit_block_for_declarations(body);
            }
            Statement::Print { value, .. } => {
                self.visit_expression_for_declarations(value);
            }
            Statement::Concurrent { body, .. } => {
                self.visit_block_for_declarations(body);
            }
        }
    }

    fn visit_expression_for_declarations(&mut self, expr: &Expression) {
        // Recursively visit expressions to find nested let/var (which don't exist in Plat)
        // and to find assignments
        match expr {
            Expression::Binary { left, op_span: _, right, .. } => {
                self.visit_expression_for_declarations(left);
                self.visit_expression_for_declarations(right);
            }
            Expression::Call { args, .. } => {
                for arg in args {
                    self.visit_expression_for_declarations(&arg.value);
                }
            }
            Expression::MethodCall { object, args, .. } => {
                self.visit_expression_for_declarations(object);
                for arg in args {
                    self.visit_expression_for_declarations(&arg.value);
                }
            }
            Expression::Index { object, index, .. } => {
                self.visit_expression_for_declarations(object);
                self.visit_expression_for_declarations(index);
            }
            Expression::MemberAccess { object, .. } => {
                self.visit_expression_for_declarations(object);
            }
            Expression::Assignment { target, value, .. } => {
                self.visit_expression_for_declarations(target);
                self.visit_expression_for_declarations(value);
            }
            Expression::Cast { value, .. } => {
                self.visit_expression_for_declarations(value);
            }
            Expression::EnumConstructor { args, .. } => {
                for arg in args {
                    self.visit_expression_for_declarations(&arg.value);
                }
            }
            _ => {}
        }
    }

    fn visit_function_for_usages(&mut self, func: &Function) {
        self.visit_block_for_usages(&func.body);
    }

    fn visit_block_for_usages(&mut self, block: &Block) {
        for stmt in &block.statements {
            self.visit_statement_for_usages(stmt);
        }
    }

    fn visit_statement_for_usages(&mut self, stmt: &Statement) {
        match stmt {
            Statement::Let { value, .. } | Statement::Var { value, .. } => {
                self.visit_expression_for_usages(value);
            }
            Statement::Expression(expr) => {
                self.visit_expression_for_usages(expr);
            }
            Statement::Return { value, .. } => {
                if let Some(expr) = value {
                    self.visit_expression_for_usages(expr);
                }
            }
            Statement::If { condition, then_branch, else_branch, .. } => {
                self.visit_expression_for_usages(condition);
                self.visit_block_for_usages(then_branch);
                if let Some(else_block) = else_branch {
                    self.visit_block_for_usages(else_block);
                }
            }
            Statement::While { condition, body, .. } => {
                self.visit_expression_for_usages(condition);
                self.visit_block_for_usages(body);
            }
            Statement::For { iterable, body, .. } => {
                self.visit_expression_for_usages(iterable);
                self.visit_block_for_usages(body);
            }
            Statement::Print { value, .. } => {
                self.visit_expression_for_usages(value);
            }
            Statement::Concurrent { body, .. } => {
                self.visit_block_for_usages(body);
            }
        }
    }

    fn visit_expression_for_usages(&mut self, expr: &Expression) {
        match expr {
            Expression::Identifier { name, span } => {
                // This is a usage of a variable
                self.variable_usages.entry(name.clone()).or_insert_with(Vec::new).push(span.clone());
            }
            Expression::Binary { left, op_span: _, right, .. } => {
                self.visit_expression_for_usages(left);
                self.visit_expression_for_usages(right);
            }
            Expression::Call { args, .. } => {
                for arg in args {
                    self.visit_expression_for_usages(&arg.value);
                }
            }
            Expression::MethodCall { object, args, .. } => {
                self.visit_expression_for_usages(object);
                for arg in args {
                    self.visit_expression_for_usages(&arg.value);
                }
            }
            Expression::Index { object, index, .. } => {
                self.visit_expression_for_usages(object);
                self.visit_expression_for_usages(index);
            }
            Expression::MemberAccess { object, .. } => {
                self.visit_expression_for_usages(object);
            }
            Expression::Assignment { target: _, value, .. } => {
                // Don't count the target as a usage (it's being assigned to)
                // Only count the value side
                self.visit_expression_for_usages(value);
            }
            Expression::Cast { value, .. } => {
                self.visit_expression_for_usages(value);
            }
            Expression::EnumConstructor { args, .. } => {
                for arg in args {
                    self.visit_expression_for_usages(&arg.value);
                }
            }
            _ => {}
        }
    }

    fn expression_to_string(&self, expr: &Expression) -> String {
        // Simple conversion of expression to string
        // For now, we'll use a basic representation
        match expr {
            Expression::Literal(lit) => self.literal_to_string(lit),
            Expression::Identifier { name, .. } => {
                name.clone()
            }
            Expression::Binary { left, op, op_span: _, right, .. } => {
                format!("{} {} {}", self.expression_to_string(left), Self::binary_op_to_string(op), self.expression_to_string(right))
            }
            Expression::Call { function, args, .. } => {
                let arg_strs: Vec<String> = args.iter().map(|arg| {
                    format!("{} = {}", arg.name, self.expression_to_string(&arg.value))
                }).collect();
                format!("{}({})", function, arg_strs.join(", "))
            }
            Expression::MethodCall { object, method, args, .. } => {
                let arg_strs: Vec<String> = args.iter().map(|arg| {
                    format!("{} = {}", arg.name, self.expression_to_string(&arg.value))
                }).collect();
                format!("{}.{}({})", self.expression_to_string(object), method, arg_strs.join(", "))
            }
            Expression::MemberAccess { object, member, .. } => {
                format!("{}.{}", self.expression_to_string(object), member)
            }
            Expression::ConstructorCall { class_name, .. } => {
                format!("{}::new()", class_name)
            }
            Expression::Cast { value, target_type, .. } => {
                format!("cast(value = {}, target = {})", self.expression_to_string(value), Self::type_to_string(target_type))
            }
            _ => {
                // For complex expressions, we'd need to reconstruct them properly
                // For now, return a placeholder
                "/* complex expression */".to_string()
            }
        }
    }

    fn literal_to_string(&self, lit: &Literal) -> String {
        match lit {
            Literal::Bool(value, _) => value.to_string(),
            Literal::Integer(value, ty, _) => {
                format!("{}{}", value, Self::int_type_to_suffix(ty))
            }
            Literal::Float(value, ty, _) => {
                format!("{}{}", value, Self::float_type_to_suffix(ty))
            }
            Literal::String(value, _) => {
                format!("\"{}\"", value)
            }
            Literal::InterpolatedString(_, _) => {
                "/* interpolated string */".to_string()
            }
            Literal::Array(_, _) => {
                "/* array literal */".to_string()
            }
            Literal::Dict(_, _) => {
                "/* dict literal */".to_string()
            }
            Literal::Set(_, _) => {
                "/* set literal */".to_string()
            }
        }
    }

    fn int_type_to_suffix(ty: &IntType) -> &'static str {
        match ty {
            IntType::I8 => "i8",
            IntType::I16 => "i16",
            IntType::I32 => "i32",
            IntType::I64 => "i64",
        }
    }

    fn float_type_to_suffix(ty: &FloatType) -> &'static str {
        match ty {
            FloatType::F8 => "f8",
            FloatType::F16 => "f16",
            FloatType::F32 => "f32",
            FloatType::F64 => "f64",
        }
    }

    fn binary_op_to_string(op: &BinaryOp) -> &'static str {
        match op {
            BinaryOp::Add => "+",
            BinaryOp::Subtract => "-",
            BinaryOp::Multiply => "*",
            BinaryOp::Divide => "/",
            BinaryOp::Modulo => "%",
            BinaryOp::Equal => "==",
            BinaryOp::NotEqual => "!=",
            BinaryOp::Less => "<",
            BinaryOp::LessEqual => "<=",
            BinaryOp::Greater => ">",
            BinaryOp::GreaterEqual => ">=",
            BinaryOp::And => "&&",
            BinaryOp::Or => "||",
        }
    }

    fn type_to_string(ty: &Type) -> String {
        match ty {
            Type::Int8(_) => "Int8".to_string(),
            Type::Int16(_) => "Int16".to_string(),
            Type::Int32(_) => "Int32".to_string(),
            Type::Int64(_) => "Int64".to_string(),
            Type::Float8(_) => "Float8".to_string(),
            Type::Float16(_) => "Float16".to_string(),
            Type::Float32(_) => "Float32".to_string(),
            Type::Float64(_) => "Float64".to_string(),
            Type::String(_) => "String".to_string(),
            Type::Bool(_) => "Bool".to_string(),
            Type::Named(name, _, _) => name.clone(),
            Type::List(elem_ty, _) => format!("List<{}>", Self::type_to_string(elem_ty)),
            Type::Dict(key_ty, val_ty, _) => {
                format!("Dict<{}, {}>", Self::type_to_string(key_ty), Self::type_to_string(val_ty))
            }
            Type::Set(elem_ty, _) => format!("Set<{}>", Self::type_to_string(elem_ty)),
        }
    }

    fn get_expression_span(&self, expr: &Expression) -> Span {
        match expr {
            Expression::Literal(lit) => self.get_literal_span(lit),
            Expression::Identifier { span, .. } => span.clone(),
            Expression::Binary { op_span: _, span, .. } => span.clone(),
            Expression::Unary { op_span: _, span, .. } => span.clone(),
            Expression::Call { span, .. } => span.clone(),
            Expression::Assignment { span, .. } => span.clone(),
            Expression::Index { span, .. } => span.clone(),
            Expression::MethodCall { span, .. } => span.clone(),
            Expression::Block(block) => block.span.clone(),
            Expression::EnumConstructor { span, .. } => span.clone(),
            Expression::Match { span, .. } => span.clone(),
            Expression::Try { span, .. } => span.clone(),
            Expression::Self_ { span } => span.clone(),
            Expression::MemberAccess { span, .. } => span.clone(),
            Expression::ConstructorCall { span, .. } => span.clone(),
            Expression::SuperCall { span, .. } => span.clone(),
            Expression::Range { span, .. } => span.clone(),
            Expression::If { span, .. } => span.clone(),
            Expression::Cast { span, .. } => span.clone(),
            Expression::Spawn { span, .. } => span.clone(),
        }
    }

    fn get_literal_span(&self, lit: &Literal) -> Span {
        match lit {
            Literal::Bool(_, span) => span.clone(),
            Literal::Integer(_, _, span) => span.clone(),
            Literal::Float(_, _, span) => span.clone(),
            Literal::String(_, span) => span.clone(),
            Literal::InterpolatedString(_, span) => span.clone(),
            Literal::Array(_, span) => span.clone(),
            Literal::Dict(_, span) => span.clone(),
            Literal::Set(_, span) => span.clone(),
        }
    }
}
