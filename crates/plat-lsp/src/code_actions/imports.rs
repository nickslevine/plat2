use plat_ast::*;
use plat_lexer::Span;
use std::collections::HashSet;

/// Finder for unused import declarations
pub struct UnusedImportsFinder {
    start_offset: usize,
    end_offset: usize,
    pub unused_imports: Vec<UnusedImport>,
    referenced_identifiers: HashSet<String>, // Track all identifiers used in the code
}

#[derive(Debug, Clone)]
pub struct UnusedImport {
    pub module_path: Vec<String>,  // e.g., ["std", "net"]
    pub span: Span,
}

impl UnusedImportsFinder {
    pub fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            unused_imports: Vec::new(),
            referenced_identifiers: HashSet::new(),
        }
    }

    fn check_range(&self, span: &Span) -> bool {
        // Check if the span overlaps with the requested range
        span.start <= self.end_offset && span.end >= self.start_offset
    }

    pub fn visit_program(&mut self, program: &Program) {
        // First pass: collect all referenced identifiers
        for func in &program.functions {
            self.collect_identifiers_from_function(func);
        }
        for class in &program.classes {
            for method in &class.methods {
                self.collect_identifiers_from_function(method);
            }
        }
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                self.collect_identifiers_from_function(func);
            }
        }
        for bench_block in &program.bench_blocks {
            for func in &bench_block.functions {
                self.collect_identifiers_from_function(func);
            }
        }

        // Second pass: check which imports are unused
        for use_decl in &program.use_decls {
            if !self.check_range(&use_decl.span) {
                continue; // Skip if not in requested range
            }

            // Check if any part of the module path appears in referenced identifiers
            // This is a heuristic: we check if any component of the path is referenced
            let is_used = use_decl.path.iter().any(|component| {
                self.referenced_identifiers.contains(component)
            });

            if !is_used {
                self.unused_imports.push(UnusedImport {
                    module_path: use_decl.path.clone(),
                    span: use_decl.span.clone(),
                });
            }
        }
    }

    fn collect_identifiers_from_function(&mut self, func: &Function) {
        self.collect_identifiers_from_block(&func.body);
    }

    fn collect_identifiers_from_block(&mut self, block: &Block) {
        for stmt in &block.statements {
            self.collect_identifiers_from_statement(stmt);
        }
    }

    fn collect_identifiers_from_statement(&mut self, stmt: &Statement) {
        match stmt {
            Statement::Let { value, .. } | Statement::Var { value, .. } => {
                self.collect_identifiers_from_expression(value);
            }
            Statement::Expression(expr) => {
                self.collect_identifiers_from_expression(expr);
            }
            Statement::Return { value, .. } => {
                if let Some(expr) = value {
                    self.collect_identifiers_from_expression(expr);
                }
            }
            Statement::If { condition, then_branch, else_branch, .. } => {
                self.collect_identifiers_from_expression(condition);
                self.collect_identifiers_from_block(then_branch);
                if let Some(else_block) = else_branch {
                    self.collect_identifiers_from_block(else_block);
                }
            }
            Statement::While { condition, body, .. } => {
                self.collect_identifiers_from_expression(condition);
                self.collect_identifiers_from_block(body);
            }
            Statement::For { iterable, body, .. } => {
                self.collect_identifiers_from_expression(iterable);
                self.collect_identifiers_from_block(body);
            }
            Statement::Print { value, .. } => {
                self.collect_identifiers_from_expression(value);
            }
            Statement::Concurrent { body, .. } => {
                self.collect_identifiers_from_block(body);
            }
        }
    }

    fn collect_identifiers_from_expression(&mut self, expr: &Expression) {
        match expr {
            Expression::Identifier { name, .. } => {
                self.referenced_identifiers.insert(name.clone());
            }
            Expression::Call { function, args, .. } => {
                self.referenced_identifiers.insert(function.clone());
                for arg in args {
                    self.collect_identifiers_from_expression(&arg.value);
                }
            }
            Expression::MethodCall { object, method, args, .. } => {
                self.referenced_identifiers.insert(method.clone());
                self.collect_identifiers_from_expression(object);
                for arg in args {
                    self.collect_identifiers_from_expression(&arg.value);
                }
            }
            Expression::ConstructorCall { class_name, args, .. } => {
                self.referenced_identifiers.insert(class_name.clone());
                for arg in args {
                    self.collect_identifiers_from_expression(&arg.value);
                }
            }
            Expression::EnumConstructor { enum_name, variant, args, .. } => {
                self.referenced_identifiers.insert(enum_name.clone());
                self.referenced_identifiers.insert(variant.clone());
                for arg in args {
                    self.collect_identifiers_from_expression(&arg.value);
                }
            }
            Expression::Binary { left, op_span: _, right, .. } => {
                self.collect_identifiers_from_expression(left);
                self.collect_identifiers_from_expression(right);
            }
            Expression::Unary { op_span: _, operand, .. } => {
                self.collect_identifiers_from_expression(operand);
            }
            Expression::Match { value, arms, .. } => {
                self.collect_identifiers_from_expression(value);
                for arm in arms {
                    self.collect_identifiers_from_expression(&arm.body);
                }
            }
            Expression::Block(block) => {
                self.collect_identifiers_from_block(block);
            }
            Expression::If { condition, then_branch, else_branch, .. } => {
                self.collect_identifiers_from_expression(condition);
                self.collect_identifiers_from_expression(then_branch);
                if let Some(else_expr) = else_branch {
                    self.collect_identifiers_from_expression(else_expr);
                }
            }
            Expression::Assignment { target, value, .. } => {
                self.collect_identifiers_from_expression(target);
                self.collect_identifiers_from_expression(value);
            }
            Expression::Index { object, index, .. } => {
                self.collect_identifiers_from_expression(object);
                self.collect_identifiers_from_expression(index);
            }
            Expression::MemberAccess { object, member, .. } => {
                self.referenced_identifiers.insert(member.clone());
                self.collect_identifiers_from_expression(object);
            }
            Expression::Range { start, end, .. } => {
                self.collect_identifiers_from_expression(start);
                self.collect_identifiers_from_expression(end);
            }
            Expression::Cast { value, .. } => {
                self.collect_identifiers_from_expression(value);
            }
            Expression::SuperCall { args, .. } => {
                for arg in args {
                    self.collect_identifiers_from_expression(&arg.value);
                }
            }
            Expression::Try { expression, .. } => {
                self.collect_identifiers_from_expression(expression);
            }
            Expression::Spawn { body, .. } => {
                self.collect_identifiers_from_expression(body);
            }
            Expression::Literal(lit) => {
                self.collect_identifiers_from_literal(lit);
            }
            Expression::Self_ { .. } => {
                // No identifiers to track
            }
        }
    }

    fn collect_identifiers_from_literal(&mut self, lit: &Literal) {
        match lit {
            Literal::InterpolatedString(parts, _) => {
                for part in parts {
                    if let InterpolationPart::Expression(expr) = part {
                        self.collect_identifiers_from_expression(expr);
                    }
                }
            }
            Literal::Array(elements, _) => {
                for elem in elements {
                    self.collect_identifiers_from_expression(elem);
                }
            }
            Literal::Dict(pairs, _) => {
                for (key, value) in pairs {
                    self.collect_identifiers_from_expression(key);
                    self.collect_identifiers_from_expression(value);
                }
            }
            Literal::Set(elements, _) => {
                for elem in elements {
                    self.collect_identifiers_from_expression(elem);
                }
            }
            _ => {
                // No identifiers in other literals
            }
        }
    }
}

/// Organize Imports Finder - collects and sorts import declarations
pub struct OrganizeImportsFinder {
    start_offset: usize,
    end_offset: usize,
    pub imports: Vec<ImportDecl>,
    has_imports_in_range: bool,
}

#[derive(Debug, Clone)]
pub struct ImportDecl {
    pub path: Vec<String>,
    pub span: Span,
}

impl OrganizeImportsFinder {
    pub fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            imports: Vec::new(),
            has_imports_in_range: false,
        }
    }

    fn check_range(&self, span: &Span) -> bool {
        // Check if the span overlaps with the requested range
        span.start <= self.end_offset && span.end >= self.start_offset
    }

    pub fn visit_program(&mut self, program: &Program) {
        // Collect all import declarations
        for use_decl in &program.use_decls {
            self.imports.push(ImportDecl {
                path: use_decl.path.clone(),
                span: use_decl.span.clone(),
            });

            // Check if any import is in the requested range
            if self.check_range(&use_decl.span) {
                self.has_imports_in_range = true;
            }
        }
    }

    pub fn get_organized_imports(&self) -> Option<(String, Span)> {
        if self.imports.is_empty() || !self.has_imports_in_range {
            return None;
        }

        // Sort imports: std library first, then others, all alphabetically
        let mut std_imports: Vec<&ImportDecl> = self.imports.iter()
            .filter(|imp| imp.path.first().map(|s| s.as_str()) == Some("std"))
            .collect();
        let mut other_imports: Vec<&ImportDecl> = self.imports.iter()
            .filter(|imp| imp.path.first().map(|s| s.as_str()) != Some("std"))
            .collect();

        // Sort each group alphabetically
        std_imports.sort_by(|a, b| a.path.cmp(&b.path));
        other_imports.sort_by(|a, b| a.path.cmp(&b.path));

        // Build organized import text
        let mut organized = String::new();
        for imp in &std_imports {
            organized.push_str(&format!("use {};\n", imp.path.join("::")));
        }
        if !std_imports.is_empty() && !other_imports.is_empty() {
            organized.push('\n'); // Blank line between groups
        }
        for imp in &other_imports {
            organized.push_str(&format!("use {};\n", imp.path.join("::")));
        }

        // Find the span covering all imports
        if let (Some(first), Some(last)) = (self.imports.first(), self.imports.last()) {
            let start = first.span.start.min(last.span.start);
            let end = first.span.end.max(last.span.end);
            let span = Span { start, end };
            Some((organized, span))
        } else {
            None
        }
    }
}
