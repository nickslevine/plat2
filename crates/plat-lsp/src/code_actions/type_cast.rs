use plat_ast::*;
use plat_lexer::Span;

/// Type Mismatch Finder - detects potential type mismatches that can be fixed with cast()
pub struct TypeMismatchFinder {
    start_offset: usize,
    end_offset: usize,
    pub mismatches: Vec<TypeMismatch>,
}

#[derive(Debug, Clone)]
pub struct TypeMismatch {
    pub variable_name: String,
    pub expected_type: String,  // The type annotation on the variable
    pub value_span: Span,       // Span of the value being assigned
    pub value_text: String,     // Text of the value (for generating cast)
}

impl TypeMismatchFinder {
    pub fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            mismatches: Vec::new(),
        }
    }

    fn check_range(&self, span: &Span) -> bool {
        span.start <= self.end_offset && span.end >= self.start_offset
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

    pub fn visit_program(&mut self, program: &Program) {
        // Check functions
        for func in &program.functions {
            self.visit_function(func);
        }

        // Check classes
        for class in &program.classes {
            for method in &class.methods {
                self.visit_function(method);
            }
        }

        // Check test blocks
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                self.visit_function(func);
            }
        }

        // Check bench blocks
        for bench_block in &program.bench_blocks {
            for func in &bench_block.functions {
                self.visit_function(func);
            }
        }
    }

    fn visit_function(&mut self, func: &Function) {
        self.visit_block(&func.body);
    }

    fn visit_block(&mut self, block: &Block) {
        for stmt in &block.statements {
            self.visit_statement(stmt);
        }
    }

    fn visit_statement(&mut self, stmt: &Statement) {
        match stmt {
            Statement::Let { name, ty, value, .. } |
            Statement::Var { name, ty, value, .. } => {
                // Check if the statement is in range
                let value_span = self.get_expression_span(value);
                if self.check_range(&value_span) {
                    self.check_assignment(name, ty, value);
                }
            }
            Statement::If { then_branch, else_branch, .. } => {
                self.visit_block(then_branch);
                if let Some(else_block) = else_branch {
                    self.visit_block(else_block);
                }
            }
            Statement::While { body, .. } | Statement::For { body, .. } |
            Statement::Concurrent { body, .. } => {
                self.visit_block(body);
            }
            _ => {}
        }
    }

    fn check_assignment(&mut self, _var_name: &str, type_ann: &Type, value: &Expression) {
        // Only handle simple identifier or literal assignments for now
        // This is a pragmatic AST-only approach
        let type_name = self.type_to_string(type_ann);

        // Check if this is a numeric type (the common case for type mismatches)
        if !self.is_numeric_type(&type_name) {
            return;  // Only handle numeric types for now
        }

        let value_span = self.get_expression_span(value);

        match value {
            // Case 1: Assigning an identifier (e.g., let y: Int32 = x)
            // We can't know the type of x without HIR, but we can offer to add cast() as a quick fix
            Expression::Identifier { name, .. } => {
                // For identifiers, we always offer cast() as an option
                // The user can apply it if they know there's a type mismatch
                self.mismatches.push(TypeMismatch {
                    variable_name: _var_name.to_string(),
                    expected_type: type_name.clone(),
                    value_span,
                    value_text: name.clone(),
                });
            }

            // Case 2: Assigning an integer literal with a different type suffix
            // (e.g., let x: Int32 = 100i64)
            Expression::Literal(Literal::Integer(_value, int_type, _)) => {
                let literal_type = self.int_type_to_string(*int_type);
                if literal_type != type_name {
                    // Type mismatch detected! Need to construct the literal text
                    let value_text = self.format_int_literal(*_value, *int_type);
                    self.mismatches.push(TypeMismatch {
                        variable_name: _var_name.to_string(),
                        expected_type: type_name.clone(),
                        value_span,
                        value_text,
                    });
                }
            }

            // Case 3: Assigning a float literal with a different type suffix
            // (e.g., let x: Float32 = 3.14f64)
            Expression::Literal(Literal::Float(_value, float_type, _)) => {
                let literal_type = self.float_type_to_string(*float_type);
                if literal_type != type_name {
                    // Type mismatch detected!
                    let value_text = self.format_float_literal(*_value, *float_type);
                    self.mismatches.push(TypeMismatch {
                        variable_name: _var_name.to_string(),
                        expected_type: type_name.clone(),
                        value_span,
                        value_text,
                    });
                }
            }

            _ => {
                // For other expressions, we'd need full type checking
                // Skip for now (future enhancement with HIR integration)
            }
        }
    }

    fn is_numeric_type(&self, type_name: &str) -> bool {
        matches!(
            type_name,
            "Int8" | "Int16" | "Int32" | "Int64" |
            "Float8" | "Float16" | "Float32" | "Float64"
        )
    }

    fn int_type_to_string(&self, int_type: IntType) -> String {
        match int_type {
            IntType::I8 => "Int8".to_string(),
            IntType::I16 => "Int16".to_string(),
            IntType::I32 => "Int32".to_string(),
            IntType::I64 => "Int64".to_string(),
        }
    }

    fn float_type_to_string(&self, float_type: FloatType) -> String {
        match float_type {
            FloatType::F8 => "Float8".to_string(),
            FloatType::F16 => "Float16".to_string(),
            FloatType::F32 => "Float32".to_string(),
            FloatType::F64 => "Float64".to_string(),
        }
    }

    fn format_int_literal(&self, value: i64, int_type: IntType) -> String {
        match int_type {
            IntType::I8 => format!("{}i8", value),
            IntType::I16 => format!("{}i16", value),
            IntType::I32 => format!("{}i32", value),
            IntType::I64 => format!("{}i64", value),
        }
    }

    fn format_float_literal(&self, value: f64, float_type: FloatType) -> String {
        match float_type {
            FloatType::F8 => format!("{}f8", value),
            FloatType::F16 => format!("{}f16", value),
            FloatType::F32 => format!("{}f32", value),
            FloatType::F64 => format!("{}f64", value),
        }
    }

    fn type_to_string(&self, ty: &Type) -> String {
        match ty {
            Type::Bool(_) => "Bool".to_string(),
            Type::Int8(_) => "Int8".to_string(),
            Type::Int16(_) => "Int16".to_string(),
            Type::Int32(_) => "Int32".to_string(),
            Type::Int64(_) => "Int64".to_string(),
            Type::Float8(_) => "Float8".to_string(),
            Type::Float16(_) => "Float16".to_string(),
            Type::Float32(_) => "Float32".to_string(),
            Type::Float64(_) => "Float64".to_string(),
            Type::String(_) => "String".to_string(),
            Type::Named(name, _type_args, _) => name.clone(),
            _ => String::new(),  // Skip complex types for now
        }
    }
}
