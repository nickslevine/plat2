use plat_ast::*;
use plat_lexer::Span;

/// Find string concatenations that can be converted to interpolation
pub struct StringConcatFinder {
    start_offset: usize,
    end_offset: usize,
    pub concatenations: Vec<StringConcatenation>,
}

#[derive(Debug, Clone)]
pub struct StringConcatenation {
    pub span: Span,
    pub interpolated: String,
}

impl StringConcatFinder {
    pub fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            concatenations: Vec::new(),
        }
    }

    fn check_range(&self, span: &Span) -> bool {
        // Check if the span overlaps with the requested range
        span.start <= self.end_offset && span.end >= self.start_offset
    }

    pub fn visit_program(&mut self, program: &Program) {
        for func in &program.functions {
            self.visit_function(func);
        }
        for class in &program.classes {
            for method in &class.methods {
                self.visit_function(method);
            }
        }
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                self.visit_function(func);
            }
        }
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
            Statement::Let { value, .. } | Statement::Var { value, .. } => {
                self.visit_expression(value);
            }
            Statement::Expression(expr) => {
                self.visit_expression(expr);
            }
            Statement::Return { value, .. } => {
                if let Some(expr) = value {
                    self.visit_expression(expr);
                }
            }
            Statement::If { condition, then_branch, else_branch, .. } => {
                self.visit_expression(condition);
                self.visit_block(then_branch);
                if let Some(else_block) = else_branch {
                    self.visit_block(else_block);
                }
            }
            Statement::While { condition, body, .. } => {
                self.visit_expression(condition);
                self.visit_block(body);
            }
            Statement::For { iterable, body, .. } => {
                self.visit_expression(iterable);
                self.visit_block(body);
            }
            Statement::Print { value, .. } => {
                self.visit_expression(value);
            }
            Statement::Concurrent { body, .. } => {
                self.visit_block(body);
            }
        }
    }

    fn visit_expression(&mut self, expr: &Expression) {
        // Check if this is a string concatenation
        if let Expression::Binary { left, op, op_span: _, right, span } = expr {
            if matches!(op, BinaryOp::Add) {
                // Check if this looks like a string concatenation
                // We detect this by checking if either operand is a string literal
                // or if the expression contains function calls to string conversion functions
                if self.is_likely_string_concat(left) || self.is_likely_string_concat(right) {
                    if self.check_range(span) {
                        // Try to convert this concatenation to interpolation
                        let mut parts = Vec::new();
                        self.collect_concat_parts(expr, &mut parts);

                        // Build the interpolated string
                        if let Some(interpolated) = self.build_interpolated_string(&parts) {
                            self.concatenations.push(StringConcatenation {
                                span: span.clone(),
                                interpolated,
                            });
                        }
                    }
                }
            }
        }

        // Continue visiting nested expressions
        match expr {
            Expression::Binary { left, op_span: _, right, .. } => {
                self.visit_expression(left);
                self.visit_expression(right);
            }
            Expression::Unary { op_span: _, operand, .. } => {
                self.visit_expression(operand);
            }
            Expression::Call { args, .. } => {
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::MethodCall { object, args, .. } => {
                self.visit_expression(object);
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::Assignment { target, value, .. } => {
                self.visit_expression(target);
                self.visit_expression(value);
            }
            Expression::Index { object, index, .. } => {
                self.visit_expression(object);
                self.visit_expression(index);
            }
            Expression::Block(block) => {
                self.visit_block(block);
            }
            Expression::EnumConstructor { args, .. } => {
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::ConstructorCall { args, .. } => {
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::SuperCall { args, .. } => {
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::Match { value, arms, .. } => {
                self.visit_expression(value);
                for arm in arms {
                    self.visit_expression(&arm.body);
                }
            }
            Expression::Try { expression, .. } => {
                self.visit_expression(expression);
            }
            Expression::MemberAccess { object, .. } => {
                self.visit_expression(object);
            }
            Expression::Range { start, end, .. } => {
                self.visit_expression(start);
                self.visit_expression(end);
            }
            Expression::If { condition, then_branch, else_branch, .. } => {
                self.visit_expression(condition);
                self.visit_expression(then_branch);
                if let Some(else_expr) = else_branch {
                    self.visit_expression(else_expr);
                }
            }
            Expression::Cast { value, .. } => {
                self.visit_expression(value);
            }
            Expression::Spawn { body, .. } => {
                self.visit_expression(body);
            }
            Expression::Literal(lit) => {
                self.visit_literal(lit);
            }
            Expression::Identifier { .. } | Expression::Self_ { .. } => {
                // Leaf nodes
            }
        }
    }

    fn visit_literal(&mut self, lit: &Literal) {
        match lit {
            Literal::Array(elements, _) => {
                for elem in elements {
                    self.visit_expression(elem);
                }
            }
            Literal::Dict(pairs, _) => {
                for (key, value) in pairs {
                    self.visit_expression(key);
                    self.visit_expression(value);
                }
            }
            Literal::Set(elements, _) => {
                for elem in elements {
                    self.visit_expression(elem);
                }
            }
            Literal::InterpolatedString(parts, _) => {
                for part in parts {
                    if let InterpolationPart::Expression(expr) = part {
                        self.visit_expression(expr);
                    }
                }
            }
            _ => {}
        }
    }

    /// Check if an expression is likely a string concatenation
    fn is_likely_string_concat(&self, expr: &Expression) -> bool {
        match expr {
            Expression::Literal(Literal::String(_, _)) => true,
            Expression::Identifier { .. } => true,
            Expression::Call { function, .. } => {
                // Common string conversion functions
                function.contains("to_string") || function == "int_to_string" || function == "float_to_string"
            }
            Expression::MethodCall { .. } => true,
            Expression::Binary { op, op_span: _, .. } => matches!(op, BinaryOp::Add),
            _ => false,
        }
    }

    /// Collect all parts of a concatenation chain (a + b + c becomes [a, b, c])
    fn collect_concat_parts(&self, expr: &Expression, parts: &mut Vec<Expression>) {
        match expr {
            Expression::Binary { left, op, op_span: _, right, .. } if matches!(op, BinaryOp::Add) => {
                // Recursively collect left side
                self.collect_concat_parts(left, parts);
                // Recursively collect right side
                self.collect_concat_parts(right, parts);
            }
            _ => {
                // Base case: this is a leaf expression
                parts.push(expr.clone());
            }
        }
    }

    /// Build an interpolated string from the collected parts
    fn build_interpolated_string(&self, parts: &[Expression]) -> Option<String> {
        let mut result = String::from("\"");

        for part in parts {
            match part {
                Expression::Literal(Literal::String(s, _)) => {
                    // Strip quotes from string literals and add the content
                    result.push_str(s);
                }
                Expression::Identifier { name, .. } => {
                    // Interpolate identifiers
                    result.push_str("${");
                    result.push_str(name);
                    result.push('}');
                }
                Expression::Call { function, args, .. } => {
                    // For function calls, we need to extract the value being converted
                    // Common pattern: int_to_string(value = x) becomes ${x}
                    if function.contains("to_string") && !args.is_empty() {
                        if let Expression::Identifier { name, .. } = &args[0].value {
                            result.push_str("${");
                            result.push_str(name);
                            result.push('}');
                        } else {
                            // Complex expression - use the whole thing
                            result.push_str("${");
                            result.push_str(&self.format_expression(&args[0].value));
                            result.push('}');
                        }
                    } else {
                        // Other function calls - interpolate as is
                        result.push_str("${");
                        result.push_str(function);
                        result.push_str("(...)}");
                    }
                }
                _ => {
                    // For other expressions, interpolate them
                    result.push_str("${");
                    result.push_str(&self.format_expression(part));
                    result.push('}');
                }
            }
        }

        result.push('"');
        Some(result)
    }

    /// Format an expression as a string (simplified)
    fn format_expression(&self, expr: &Expression) -> String {
        match expr {
            Expression::Identifier { name, .. } => name.clone(),
            Expression::Literal(Literal::String(s, _)) => format!("\"{}\"", s),
            Expression::Literal(Literal::Integer(n, _, _)) => n.to_string(),
            Expression::Literal(Literal::Float(f, _, _)) => f.to_string(),
            Expression::Literal(Literal::Bool(b, _)) => b.to_string(),
            Expression::MemberAccess { object, member, .. } => {
                format!("{}.{}", self.format_expression(object), member)
            }
            Expression::Call { function, .. } => format!("{}(...)", function),
            _ => "...".to_string(),
        }
    }
}
