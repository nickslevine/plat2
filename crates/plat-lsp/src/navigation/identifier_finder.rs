use plat_ast::*;
use plat_lexer::Span;

/// Find identifier at a specific byte offset in the AST
pub struct IdentifierFinder {
    target_offset: usize,
    pub found_identifier: Option<String>,
}

impl IdentifierFinder {
    pub fn new(offset: usize) -> Self {
        Self {
            target_offset: offset,
            found_identifier: None,
        }
    }

    fn check_span(&mut self, span: &Span, name: &str) {
        if span.start <= self.target_offset && self.target_offset <= span.end {
            self.found_identifier = Some(name.to_string());
        }
    }

    pub fn visit_program(&mut self, program: &Program) {
        // Search through functions
        for func in &program.functions {
            self.visit_function(func);
        }

        // Search through classes
        for class in &program.classes {
            self.visit_class(class);
        }

        // Search through enums
        for enum_decl in &program.enums {
            self.visit_enum(enum_decl);
        }

        // Search test blocks
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                self.visit_function(func);
            }
        }

        // Search bench blocks
        for bench_block in &program.bench_blocks {
            for func in &bench_block.functions {
                self.visit_function(func);
            }
        }
    }

    fn visit_function(&mut self, func: &Function) {
        self.check_span(&func.span, &func.name);
        self.visit_block(&func.body);
    }

    fn visit_class(&mut self, class: &ClassDecl) {
        self.check_span(&class.span, &class.name);
        for method in &class.methods {
            self.visit_function(method);
        }
    }

    fn visit_enum(&mut self, enum_decl: &EnumDecl) {
        self.check_span(&enum_decl.span, &enum_decl.name);
        for variant in &enum_decl.variants {
            self.check_span(&variant.span, &variant.name);
        }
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
            Statement::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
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
            Expression::Identifier { name, span } => {
                self.check_span(span, name);
            }
            Expression::Call { function, span, args, .. } => {
                self.check_span(span, function);
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::MethodCall { object, method, span, args, .. } => {
                self.visit_expression(object);
                self.check_span(span, method);
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::Binary { left, right, .. } => {
                self.visit_expression(left);
                self.visit_expression(right);
            }
            Expression::Unary { operand, .. } => {
                self.visit_expression(operand);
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
            Expression::EnumConstructor { enum_name, span, args, .. } => {
                self.check_span(span, enum_name);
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
            Expression::ConstructorCall { class_name, span, args, .. } => {
                self.check_span(span, class_name);
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::SuperCall { args, .. } => {
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::Range { start, end, .. } => {
                self.visit_expression(start);
                self.visit_expression(end);
            }
            Expression::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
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
            Expression::Literal(_) | Expression::Self_ { .. } => {
                // No identifiers to check
            }
        }
    }
}
