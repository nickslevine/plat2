use plat_ast::*;
use plat_lexer::Span;

/// Finds unreachable code (statements after return)
pub struct UnreachableCodeFinder {
    start_offset: usize,
    end_offset: usize,
    pub unreachable_ranges: Vec<(Span, String)>,  // (span of unreachable code, description)
}

impl UnreachableCodeFinder {
    pub fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            unreachable_ranges: Vec::new(),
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
        let mut found_return = false;
        let mut unreachable_start: Option<usize> = None;

        for (i, stmt) in block.statements.iter().enumerate() {
            if found_return {
                // This statement is unreachable
                if unreachable_start.is_none() {
                    unreachable_start = Some(i);
                }
            } else {
                // Check if this statement is a return
                if matches!(stmt, Statement::Return { .. }) {
                    found_return = true;
                }
                // Recursively check nested blocks
                self.visit_statement_nested(stmt);
            }
        }

        // If we found unreachable code, create a span for it
        if let Some(start_idx) = unreachable_start {
            if start_idx < block.statements.len() {
                let first_unreachable = &block.statements[start_idx];
                let last_unreachable = &block.statements[block.statements.len() - 1];

                let start_span = self.statement_span(first_unreachable);
                let end_span = self.statement_span(last_unreachable);

                if let (Some(start), Some(end)) = (start_span, end_span) {
                    let unreachable_span = Span {
                        start: start.start,
                        end: end.end,
                    };

                    if self.check_range(&unreachable_span) {
                        let count = block.statements.len() - start_idx;
                        let description = format!("{} unreachable statement(s)", count);
                        self.unreachable_ranges.push((unreachable_span, description));
                    }
                }
            }
        }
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
            Expression::Block(block) => {
                if !block.statements.is_empty() {
                    let first = self.statement_span(&block.statements[0])?;
                    let last = self.statement_span(&block.statements[block.statements.len() - 1])?;
                    Some(Span {
                        start: first.start,
                        end: last.end,
                    })
                } else {
                    None
                }
            }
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

    fn visit_statement_nested(&mut self, stmt: &Statement) {
        match stmt {
            Statement::If { then_branch, else_branch, .. } => {
                self.visit_block(then_branch);
                if let Some(else_block) = else_branch {
                    self.visit_block(else_block);
                }
            }
            Statement::For { body, .. } => {
                self.visit_block(body);
            }
            Statement::While { body, .. } => {
                self.visit_block(body);
            }
            Statement::Concurrent { body, .. } => {
                self.visit_block(body);
            }
            _ => {}
        }
    }
}
