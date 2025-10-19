use plat_ast::*;
use plat_lexer::Span;

/// Information about a missing field initialization
#[derive(Debug, Clone)]
pub struct MissingFieldInit {
    pub class_name: String,
    pub field_name: String,
    pub field_type: Type,
    pub insert_position: usize,  // Byte offset where to insert the initialization
}

/// Finds classes with missing field initializations in init()
pub struct MissingFieldInitFinder {
    start_offset: usize,
    end_offset: usize,
    pub missing_inits: Vec<MissingFieldInit>,
}

impl MissingFieldInitFinder {
    pub fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            missing_inits: Vec::new(),
        }
    }

    fn check_range(&self, span: &Span) -> bool {
        // Check if the span overlaps with the requested range
        span.start <= self.end_offset && span.end >= self.start_offset
    }

    pub fn visit_program(&mut self, program: &Program) {
        for class in &program.classes {
            self.visit_class(class);
        }
    }

    fn visit_class(&mut self, class: &ClassDecl) {
        // Find the init method
        let init_method = class.methods.iter().find(|m| m.name == "init");

        if let Some(init) = init_method {
            // Check if the init method is in the requested range
            if !self.check_range(&init.span) {
                return;
            }

            // Collect all field names
            let all_fields: Vec<_> = class.fields.iter().collect();

            // Collect initialized fields in init()
            let mut initialized_fields = std::collections::HashSet::new();
            self.collect_initialized_fields(&init.body, &mut initialized_fields);

            // Find uninitialized fields
            for field in &all_fields {
                if !initialized_fields.contains(&field.name) {
                    // Find where to insert the initialization (at the end of init body)
                    let insert_position = if !init.body.statements.is_empty() {
                        // Insert after the last statement
                        let last_stmt = &init.body.statements[init.body.statements.len() - 1];
                        if let Some(span) = self.statement_span(last_stmt) {
                            span.end
                        } else {
                            continue;
                        }
                    } else {
                        // Empty init body - would need more context
                        continue;
                    };

                    self.missing_inits.push(MissingFieldInit {
                        class_name: class.name.clone(),
                        field_name: field.name.clone(),
                        field_type: field.ty.clone(),
                        insert_position,
                    });
                }
            }
        }
    }

    fn collect_initialized_fields(&self, block: &Block, initialized: &mut std::collections::HashSet<String>) {
        for stmt in &block.statements {
            match stmt {
                Statement::Expression(Expression::Assignment { target, .. }) => {
                    // Check if this is self.field_name = ...
                    if let Expression::MemberAccess { object, member, .. } = &**target {
                        if let Expression::Self_ { .. } = &**object {
                            initialized.insert(member.clone());
                        }
                    }
                }
                Statement::If { then_branch, else_branch, .. } => {
                    self.collect_initialized_fields(then_branch, initialized);
                    if let Some(else_block) = else_branch {
                        self.collect_initialized_fields(else_block, initialized);
                    }
                }
                _ => {}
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
