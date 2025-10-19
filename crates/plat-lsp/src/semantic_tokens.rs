use plat_ast::*;
use tower_lsp::lsp_types::SemanticToken;

/// Helper to build semantic tokens from AST nodes
pub struct SemanticTokenBuilder {
    tokens: Vec<SemanticToken>,
    source: String,
    prev_line: u32,
    prev_start: u32,
}

impl SemanticTokenBuilder {
    pub fn new(source: &str) -> Self {
        Self {
            tokens: Vec::new(),
            source: source.to_string(),
            prev_line: 0,
            prev_start: 0,
        }
    }

    pub fn build(self) -> Vec<SemanticToken> {
        self.tokens
    }

    /// Add a token at the given span
    pub fn add_token(&mut self, span: &plat_lexer::Span, token_type: u32, modifiers: u32) {
        // Convert byte offsets to line/column
        let (line, col) = self.offset_to_position(span.start);
        let length = (span.end - span.start) as u32;

        let delta_line = if line >= self.prev_line {
            line - self.prev_line
        } else {
            0
        };

        let delta_start = if delta_line == 0 {
            if col >= self.prev_start {
                col - self.prev_start
            } else {
                0
            }
        } else {
            col
        };

        self.tokens.push(SemanticToken {
            delta_line,
            delta_start,
            length,
            token_type,
            token_modifiers_bitset: modifiers,
        });

        self.prev_line = line;
        self.prev_start = col;
    }

    /// Convert byte offset to (line, column)
    fn offset_to_position(&self, offset: usize) -> (u32, u32) {
        let mut line = 0u32;
        let mut col = 0u32;
        let mut current = 0;

        for ch in self.source.chars() {
            if current >= offset {
                break;
            }
            if ch == '\n' {
                line += 1;
                col = 0;
            } else {
                col += 1;
            }
            current += ch.len_utf8();
        }

        (line, col)
    }

    // Token type indices matching the legend in initialize()
    pub const KEYWORD: u32 = 0;
    pub const TYPE: u32 = 1;
    pub const FUNCTION: u32 = 2;
    pub const VARIABLE: u32 = 3;
    pub const PARAMETER: u32 = 4;
    pub const STRING: u32 = 5;
    pub const NUMBER: u32 = 6;
    pub const COMMENT: u32 = 7;
    pub const OPERATOR: u32 = 8;
    pub const NAMESPACE: u32 = 9;
    pub const CLASS: u32 = 10;
    pub const ENUM: u32 = 11;
    pub const ENUM_MEMBER: u32 = 12;
    pub const METHOD: u32 = 13;

    // Token modifier bitflags
    pub const DECLARATION: u32 = 1 << 0;
    pub const READONLY: u32 = 1 << 2;

    pub fn visit_program(&mut self, program: &Program) {
        for func in &program.functions {
            self.visit_function(func);
        }
        for enum_decl in &program.enums {
            self.visit_enum(enum_decl);
        }
        for class in &program.classes {
            self.visit_class(class);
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
        // Function name
        self.add_token(&func.span, Self::FUNCTION, Self::DECLARATION);

        // Parameters
        for param in &func.params {
            // Highlight parameter name
            self.add_token(&param.name_span, Self::PARAMETER, Self::DECLARATION);
            self.visit_type(&param.ty);
        }

        // Return type
        if let Some(ret_ty) = &func.return_type {
            self.visit_type(ret_ty);
        }

        // Body
        self.visit_block(&func.body);
    }

    fn visit_enum(&mut self, enum_decl: &EnumDecl) {
        // Enum name
        self.add_token(&enum_decl.span, Self::ENUM, Self::DECLARATION);

        // Variants
        for variant in &enum_decl.variants {
            self.add_token(&variant.span, Self::ENUM_MEMBER, Self::DECLARATION);
            for field_type in &variant.fields {
                self.visit_type(field_type);
            }
        }

        // Methods
        for method in &enum_decl.methods {
            self.visit_function(method);
        }
    }

    fn visit_class(&mut self, class: &ClassDecl) {
        // Class name
        self.add_token(&class.span, Self::CLASS, Self::DECLARATION);

        // Fields
        for field in &class.fields {
            let modifiers = if field.is_mutable {
                0
            } else {
                Self::READONLY
            };
            self.add_token(&field.span, Self::VARIABLE, Self::DECLARATION | modifiers);
            self.visit_type(&field.ty);
        }

        // Methods
        for method in &class.methods {
            self.add_token(&method.span, Self::METHOD, Self::DECLARATION);
            self.visit_function(method);
        }
    }

    fn visit_block(&mut self, block: &Block) {
        for stmt in &block.statements {
            self.visit_statement(stmt);
        }
    }

    fn visit_statement(&mut self, stmt: &Statement) {
        match stmt {
            Statement::Let { ty, value, .. } => {
                self.visit_type(ty);
                self.visit_expression(value);
            }
            Statement::Var { ty, value, .. } => {
                self.visit_type(ty);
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
            Expression::Literal(lit) => {
                self.visit_literal(lit);
            }
            Expression::Binary { left, op_span, right, .. } => {
                self.visit_expression(left);
                // Highlight the operator
                self.add_token(op_span, Self::OPERATOR, 0);
                self.visit_expression(right);
            }
            Expression::Unary { op_span, operand, .. } => {
                // Highlight the operator
                self.add_token(op_span, Self::OPERATOR, 0);
                self.visit_expression(operand);
            }
            Expression::Call { args, .. } => {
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
            Expression::MethodCall { object, args, .. } => {
                self.visit_expression(object);
                for arg in args {
                    self.visit_expression(&arg.value);
                }
            }
            Expression::Block(block) => {
                self.visit_block(block);
            }
            Expression::EnumConstructor { args, .. } => {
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
            Expression::Cast { value, target_type, .. } => {
                self.visit_expression(value);
                self.visit_type(target_type);
            }
            Expression::Spawn { body, .. } => {
                self.visit_expression(body);
            }
            Expression::Identifier { .. } | Expression::Self_ { .. } => {
                // Identifiers are handled contextually
            }
        }
    }

    fn visit_literal(&mut self, lit: &Literal) {
        match lit {
            Literal::String(_, span) => {
                self.add_token(span, Self::STRING, 0);
            }
            Literal::Integer(_, _, span) | Literal::Float(_, _, span) => {
                self.add_token(span, Self::NUMBER, 0);
            }
            Literal::Bool(_, span) => {
                self.add_token(span, Self::KEYWORD, 0);
            }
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
        }
    }

    fn visit_type(&mut self, ty: &Type) {
        // Now that Type variants have spans, we can highlight them
        let span = ty.span();
        self.add_token(&span, Self::TYPE, 0);

        // For collection types, recursively visit inner types
        match ty {
            Type::List(inner, _) => self.visit_type(inner),
            Type::Dict(key, value, _) => {
                self.visit_type(key);
                self.visit_type(value);
            }
            Type::Set(inner, _) => self.visit_type(inner),
            Type::Named(_, type_args, _) => {
                // Visit generic type parameters
                for type_arg in type_args {
                    self.visit_type(type_arg);
                }
            }
            _ => {}
        }
    }
}
