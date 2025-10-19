use plat_ast::*;
use plat_lexer::Span;

/// Find let/var statements within a range for code actions
pub struct LetVarFinder {
    start_offset: usize,
    end_offset: usize,
    pub let_statements: Vec<(String, Span, Type)>,  // (name, span, type)
    pub var_statements: Vec<(String, Span, Type)>,  // (name, span, type)
}

impl LetVarFinder {
    pub fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            let_statements: Vec::new(),
            var_statements: Vec::new(),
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
            Statement::Let { name, ty, span, value } => {
                if self.check_range(span) {
                    self.let_statements.push((name.clone(), span.clone(), ty.clone()));
                }
                self.visit_expression(value);
            }
            Statement::Var { name, ty, span, value } => {
                if self.check_range(span) {
                    self.var_statements.push((name.clone(), span.clone(), ty.clone()));
                }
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
        match expr {
            Expression::Block(block) => {
                self.visit_block(block);
            }
            Expression::If { condition, then_branch, else_branch, .. } => {
                self.visit_expression(condition);
                self.visit_expression(then_branch);
                if let Some(else_expr) = else_branch {
                    self.visit_expression(else_expr);
                }
            }
            Expression::Match { value, arms, .. } => {
                self.visit_expression(value);
                for arm in arms {
                    self.visit_expression(&arm.body);
                }
            }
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
                // No nested expressions
            }
        }
    }

    fn visit_literal(&mut self, lit: &Literal) {
        match lit {
            Literal::InterpolatedString(parts, _) => {
                for part in parts {
                    if let InterpolationPart::Expression(expr) = part {
                        self.visit_expression(expr);
                    }
                }
            }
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
            _ => {}
        }
    }
}
