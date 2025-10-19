use plat_ast::*;
use plat_lexer::Span;

#[derive(Debug, Clone)]
pub struct MissingReturn {
    pub function_name: String,
    pub return_type: Type,
    pub insert_position: usize,  // Byte offset where to insert the return statement
}

/// Finds functions with missing return statements
pub struct MissingReturnFinder {
    start_offset: usize,
    end_offset: usize,
    pub missing_returns: Vec<MissingReturn>,
}

impl MissingReturnFinder {
    pub fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            missing_returns: Vec::new(),
        }
    }

    fn check_range(&self, span: &Span) -> bool {
        // Check if the span overlaps with the requested range
        span.start <= self.end_offset && span.end >= self.start_offset
    }

    pub fn visit_program(&mut self, program: &Program) {
        // Check top-level functions
        for func in &program.functions {
            if let Some(return_type) = &func.return_type {
                self.visit_function(&func.name, return_type, &func.body, &func.span);
            }
        }

        // Check class methods
        for class in &program.classes {
            for method in &class.methods {
                // Skip init methods (they don't need explicit returns)
                if method.name == "init" {
                    continue;
                }
                if let Some(return_type) = &method.return_type {
                    self.visit_function(&method.name, return_type, &method.body, &method.span);
                }
            }
        }

        // Check enum methods
        for enum_decl in &program.enums {
            for method in &enum_decl.methods {
                if let Some(return_type) = &method.return_type {
                    self.visit_function(&method.name, return_type, &method.body, &method.span);
                }
            }
        }

        // Check test functions
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                if let Some(return_type) = &func.return_type {
                    self.visit_function(&func.name, return_type, &func.body, &func.span);
                }
            }
        }

        // Check benchmark functions
        for bench_block in &program.bench_blocks {
            for func in &bench_block.functions {
                if let Some(return_type) = &func.return_type {
                    self.visit_function(&func.name, return_type, &func.body, &func.span);
                }
            }
        }
    }

    fn visit_function(&mut self, name: &str, return_type: &Type, body: &Block, span: &Span) {
        // Check if the function is in the requested range
        if !self.check_range(span) {
            return;
        }

        // Check if function has a return statement
        if self.has_return_statement(body) {
            return;
        }

        // If no return statement, add to missing returns
        // Find where to insert the return (at the end of the function body)
        let insert_position = if !body.statements.is_empty() {
            // Insert after the last statement
            let last_stmt = &body.statements[body.statements.len() - 1];
            if let Some(stmt_span) = self.statement_span(last_stmt) {
                stmt_span.end
            } else {
                return;
            }
        } else {
            // Empty function body - would need more context
            return;
        };

        self.missing_returns.push(MissingReturn {
            function_name: name.to_string(),
            return_type: return_type.clone(),
            insert_position,
        });
    }

    fn has_return_statement(&self, block: &Block) -> bool {
        for stmt in &block.statements {
            match stmt {
                Statement::Return { .. } => return true,
                Statement::If { then_branch, else_branch, .. } => {
                    if self.has_return_statement(then_branch) {
                        return true;
                    }
                    if let Some(else_block) = else_branch {
                        if self.has_return_statement(else_block) {
                            return true;
                        }
                    }
                }
                Statement::For { body, .. } | Statement::While { body, .. } => {
                    if self.has_return_statement(body) {
                        return true;
                    }
                }
                Statement::Concurrent { body, .. } => {
                    if self.has_return_statement(body) {
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }

    fn statement_span(&self, stmt: &Statement) -> Option<Span> {
        match stmt {
            Statement::Let { span, .. } => Some(span.clone()),
            Statement::Var { span, .. } => Some(span.clone()),
            Statement::Expression(expr) => self.expression_span(expr),
            Statement::Return { span, .. } => Some(span.clone()),
            Statement::If { span, .. } => Some(span.clone()),
            Statement::For { span, .. } => Some(span.clone()),
            Statement::While { span, .. } => Some(span.clone()),
            Statement::Print { span, .. } => Some(span.clone()),
            Statement::Concurrent { span, .. } => Some(span.clone()),
        }
    }

    fn expression_span(&self, expr: &Expression) -> Option<Span> {
        match expr {
            Expression::Literal(lit) => Some(self.literal_span(lit)),
            Expression::Identifier { span, .. } => Some(span.clone()),
            Expression::Binary { op_span: _, span, .. } => Some(span.clone()),
            Expression::Unary { op_span: _, span, .. } => Some(span.clone()),
            Expression::Call { span, .. } => Some(span.clone()),
            Expression::MethodCall { span, .. } => Some(span.clone()),
            Expression::Assignment { span, .. } => Some(span.clone()),
            Expression::Index { span, .. } => Some(span.clone()),
            Expression::Block(_) => None,
            Expression::EnumConstructor { span, .. } => Some(span.clone()),
            Expression::Match { span, .. } => Some(span.clone()),
            Expression::Try { span, .. } => Some(span.clone()),
            Expression::MemberAccess { span, .. } => Some(span.clone()),
            Expression::ConstructorCall { span, .. } => Some(span.clone()),
            Expression::SuperCall { span, .. } => Some(span.clone()),
            Expression::Range { span, .. } => Some(span.clone()),
            Expression::If { span, .. } => Some(span.clone()),
            Expression::Cast { span, .. } => Some(span.clone()),
            Expression::Spawn { span, .. } => Some(span.clone()),
            Expression::Self_ { span } => Some(span.clone()),
        }
    }

    fn literal_span(&self, lit: &Literal) -> Span {
        match lit {
            Literal::Integer(_, _, span) => span.clone(),
            Literal::Float(_, _, span) => span.clone(),
            Literal::String(_, span) => span.clone(),
            Literal::Bool(_, span) => span.clone(),
            Literal::InterpolatedString(_, span) => span.clone(),
            Literal::Array(_, span) => span.clone(),
            Literal::Dict(_, span) => span.clone(),
            Literal::Set(_, span) => span.clone(),
        }
    }
}
