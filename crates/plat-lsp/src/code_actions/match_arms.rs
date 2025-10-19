use plat_ast::*;
use plat_lexer::Span;
use std::collections::HashSet;
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct MissingArm {
    pub enum_name: String,
    pub variant_name: String,
    pub field_types: Vec<Type>,
}

#[derive(Debug, Clone)]
pub struct IncompleteMatch {
    pub match_span: Span,
    pub enum_name: String,
    pub missing_arms: Vec<MissingArm>,
    pub insert_position: usize, // Where to insert the new match arm
}

/// Finder to detect match expressions missing enum variant arms
pub struct MissingMatchArmsFinder {
    start_offset: usize,
    end_offset: usize,
    pub incomplete_matches: Vec<IncompleteMatch>,
    enums: HashMap<String, EnumDecl>, // Cache of enum declarations
}

impl MissingMatchArmsFinder {
    pub fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            incomplete_matches: Vec::new(),
            enums: HashMap::new(),
        }
    }

    fn check_range(&self, span: &Span) -> bool {
        // Check if the span overlaps with the requested range
        span.start <= self.end_offset && span.end >= self.start_offset
    }

    pub fn visit_program(&mut self, program: &Program) {
        // First, collect all enum declarations
        for enum_decl in &program.enums {
            self.enums.insert(enum_decl.name.clone(), enum_decl.clone());
        }

        // Then visit all functions to find match expressions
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
        match expr {
            Expression::Match { value, arms, span } => {
                // Check if this match is in our range
                if self.check_range(span) {
                    self.check_match_exhaustiveness(value, arms, span);
                }
                // Visit nested expressions
                self.visit_expression(value);
                for arm in arms {
                    self.visit_expression(&arm.body);
                }
            }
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

    fn check_match_exhaustiveness(&mut self, _value: &Expression, arms: &[MatchArm], span: &Span) {
        // Extract enum name from the first arm pattern (if it's an enum pattern)
        let enum_name = match arms.first() {
            Some(MatchArm { pattern: plat_ast::Pattern::EnumVariant { enum_name: Some(name), .. }, .. }) => {
                name.clone()
            }
            Some(MatchArm { pattern: plat_ast::Pattern::EnumVariant { variant, .. }, .. }) => {
                // Try to infer enum from variant name
                // This is a heuristic - we look for an enum that has this variant
                let mut found_enum = None;
                for (enum_name, enum_decl) in &self.enums {
                    if enum_decl.variants.iter().any(|v| v.name == *variant) {
                        found_enum = Some(enum_name.clone());
                        break;
                    }
                }
                match found_enum {
                    Some(name) => name,
                    None => return, // Can't determine enum, skip
                }
            }
            _ => return, // Not an enum pattern, skip
        };

        // Get the enum declaration
        let enum_decl = match self.enums.get(&enum_name) {
            Some(decl) => decl,
            None => return, // Enum not found
        };

        // Collect all variants present in the match arms
        let mut covered_variants = std::collections::HashSet::new();
        for arm in arms {
            if let plat_ast::Pattern::EnumVariant { variant, .. } = &arm.pattern {
                covered_variants.insert(variant.clone());
            }
        }

        // Find missing variants
        let mut missing = Vec::new();
        for variant in &enum_decl.variants {
            if !covered_variants.contains(&variant.name) {
                missing.push(MissingArm {
                    enum_name: enum_name.clone(),
                    variant_name: variant.name.clone(),
                    field_types: variant.fields.clone(),
                });
            }
        }

        // If there are missing arms, record this match as incomplete
        if !missing.is_empty() {
            // Find insert position (after the last arm)
            let insert_position = if let Some(last_arm) = arms.last() {
                last_arm.span.end
            } else {
                span.end
            };

            self.incomplete_matches.push(IncompleteMatch {
                match_span: span.clone(),
                enum_name,
                missing_arms: missing,
                insert_position,
            });
        }
    }
}
