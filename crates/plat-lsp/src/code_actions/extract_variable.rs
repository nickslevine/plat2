use plat_ast::*;
use plat_lexer::Span;

/// Extract Variable - finds extractable expressions that could be extracted to variables
pub struct ExpressionExtractor {
    start_offset: usize,
    end_offset: usize,
    pub extractable_expressions: Vec<ExtractableExpression>,
}

#[derive(Debug, Clone)]
pub struct ExtractableExpression {
    pub span: Span,
    pub expression_text: String,  // Text of the expression to extract
    pub suggested_name: String,    // Suggested variable name
    pub statement_start: usize,    // Where to insert the variable declaration (before the statement)
}

impl ExpressionExtractor {
    pub fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            extractable_expressions: Vec::new(),
        }
    }

    fn check_range(&self, span: &Span) -> bool {
        // Check if the span is exactly within the requested range
        // (for extract variable, we want the user's selection)
        span.start >= self.start_offset && span.end <= self.end_offset
    }

    fn is_extractable(&self, expr: &Expression) -> bool {
        // Don't extract simple literals or identifiers - they're already as simple as can be
        match expr {
            Expression::Literal(Literal::Bool(_, _)) |
            Expression::Literal(Literal::Integer(_, _, _)) |
            Expression::Literal(Literal::Float(_, _, _)) |
            Expression::Literal(Literal::String(_, _)) |
            Expression::Identifier { .. } |
            Expression::Self_ { .. } => false,
            _ => true,  // Everything else is worth extracting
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

    fn suggest_variable_name(&self, expr: &Expression) -> String {
        // Generate a sensible variable name based on the expression type
        match expr {
            Expression::Binary { op_span: _, .. } => "result".to_string(),
            Expression::Unary { op_span: _, .. } => "value".to_string(),
            Expression::Call { function, .. } => {
                // Use function name as basis
                if function.contains("_") {
                    // Get the last part of the function name
                    function.split("_").last().unwrap_or("result").to_string()
                } else {
                    format!("{}_result", function.to_lowercase())
                }
            }
            Expression::MethodCall { method, .. } => {
                // Use method name as basis
                if method.contains("_") {
                    method.split("_").last().unwrap_or("result").to_string()
                } else {
                    format!("{}_result", method.to_lowercase())
                }
            }
            Expression::Index { .. } => "element".to_string(),
            Expression::EnumConstructor { variant, .. } => {
                format!("{}", variant.to_lowercase())
            }
            Expression::ConstructorCall { class_name, .. } => {
                format!("{}", class_name.to_lowercase())
            }
            Expression::MemberAccess { member, .. } => member.clone(),
            Expression::Cast { .. } => "casted_value".to_string(),
            Expression::Block(_) => "block_result".to_string(),
            Expression::If { .. } => "condition_result".to_string(),
            Expression::Match { .. } => "match_result".to_string(),
            Expression::Range { .. } => "range".to_string(),
            Expression::Spawn { .. } => "spawned_task".to_string(),
            _ => "extracted_var".to_string(),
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
        self.visit_block(&func.body, func.body.span.start);
    }

    fn visit_block(&mut self, block: &Block, _statement_boundary: usize) {
        for (i, stmt) in block.statements.iter().enumerate() {
            // For each statement, the insertion point is at its start
            let stmt_start = self.get_statement_span(stmt).start;
            self.visit_statement(stmt, stmt_start);

            // For nested blocks, statements can also be inserted
            if i < block.statements.len() {
                self.visit_statement_expressions(stmt, stmt_start);
            }
        }
    }

    fn get_statement_span(&self, stmt: &Statement) -> Span {
        match stmt {
            Statement::Let { span, .. } => span.clone(),
            Statement::Var { span, .. } => span.clone(),
            Statement::Expression(expr) => self.get_expression_span(expr),
            Statement::Return { span, .. } => span.clone(),
            Statement::If { span, .. } => span.clone(),
            Statement::While { span, .. } => span.clone(),
            Statement::For { span, .. } => span.clone(),
            Statement::Print { span, .. } => span.clone(),
            Statement::Concurrent { span, .. } => span.clone(),
        }
    }

    fn visit_statement(&mut self, stmt: &Statement, statement_start: usize) {
        match stmt {
            Statement::Let { value, .. } | Statement::Var { value, .. } => {
                self.visit_expression_for_extraction(value, statement_start);
            }
            Statement::Expression(expr) => {
                self.visit_expression_for_extraction(expr, statement_start);
            }
            Statement::Return { value, .. } => {
                if let Some(expr) = value {
                    self.visit_expression_for_extraction(expr, statement_start);
                }
            }
            Statement::If { condition, then_branch, else_branch, .. } => {
                self.visit_expression_for_extraction(condition, statement_start);
                self.visit_block(then_branch, then_branch.span.start);
                if let Some(else_block) = else_branch {
                    self.visit_block(else_block, else_block.span.start);
                }
            }
            Statement::While { condition, body, .. } => {
                self.visit_expression_for_extraction(condition, statement_start);
                self.visit_block(body, body.span.start);
            }
            Statement::For { iterable, body, .. } => {
                self.visit_expression_for_extraction(iterable, statement_start);
                self.visit_block(body, body.span.start);
            }
            Statement::Print { value, .. } => {
                self.visit_expression_for_extraction(value, statement_start);
            }
            Statement::Concurrent { body, .. } => {
                self.visit_block(body, body.span.start);
            }
        }
    }

    fn visit_statement_expressions(&mut self, stmt: &Statement, _statement_start: usize) {
        match stmt {
            Statement::If { then_branch, else_branch, .. } => {
                self.visit_block(then_branch, then_branch.span.start);
                if let Some(else_block) = else_branch {
                    self.visit_block(else_block, else_block.span.start);
                }
            }
            Statement::While { body, .. } |
            Statement::For { body, .. } |
            Statement::Concurrent { body, .. } => {
                self.visit_block(body, body.span.start);
            }
            _ => {}
        }
    }

    fn visit_expression_for_extraction(&mut self, expr: &Expression, statement_start: usize) {
        let span = self.get_expression_span(expr);

        // Check if this expression is in the selected range and is extractable
        if self.check_range(&span) && self.is_extractable(expr) {
            let suggested_name = self.suggest_variable_name(expr);
            self.extractable_expressions.push(ExtractableExpression {
                span: span.clone(),
                expression_text: String::new(),  // Will be filled in later from source
                suggested_name,
                statement_start,
            });
        }

        // Continue traversing to find nested expressions
        match expr {
            Expression::Binary { left, op_span: _, right, .. } => {
                self.visit_expression_for_extraction(left, statement_start);
                self.visit_expression_for_extraction(right, statement_start);
            }
            Expression::Unary { op_span: _, operand, .. } => {
                self.visit_expression_for_extraction(operand, statement_start);
            }
            Expression::Call { args, .. } => {
                for arg in args {
                    self.visit_expression_for_extraction(&arg.value, statement_start);
                }
            }
            Expression::MethodCall { object, args, .. } => {
                self.visit_expression_for_extraction(object, statement_start);
                for arg in args {
                    self.visit_expression_for_extraction(&arg.value, statement_start);
                }
            }
            Expression::Assignment { value, .. } => {
                self.visit_expression_for_extraction(value, statement_start);
            }
            Expression::Index { object, index, .. } => {
                self.visit_expression_for_extraction(object, statement_start);
                self.visit_expression_for_extraction(index, statement_start);
            }
            Expression::MemberAccess { object, .. } => {
                self.visit_expression_for_extraction(object, statement_start);
            }
            Expression::Cast { value, .. } => {
                self.visit_expression_for_extraction(value, statement_start);
            }
            _ => {
                // Other expressions don't need deep traversal for extraction
            }
        }
    }
}
