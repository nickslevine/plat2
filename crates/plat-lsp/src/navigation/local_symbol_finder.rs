use plat_ast::*;
use plat_lexer::Span;

/// Information about a local symbol (variable or parameter)
#[derive(Debug, Clone)]
pub struct LocalSymbolInfo {
    pub name: String,
    pub ty: Type,
    pub kind: LocalSymbolKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LocalSymbolKind {
    Parameter,
    LetVariable,
    VarVariable,
}

/// Find local symbols (variables and parameters) at a specific position
pub struct LocalSymbolFinder {
    target_offset: usize,
    pub found_symbol: Option<LocalSymbolInfo>,
}

impl LocalSymbolFinder {
    pub fn new(offset: usize) -> Self {
        Self {
            target_offset: offset,
            found_symbol: None,
        }
    }

    fn check_identifier_at_offset(&mut self, span: &Span, name: &str, ty: &Type, kind: LocalSymbolKind) {
        if span.start <= self.target_offset && self.target_offset <= span.end {
            self.found_symbol = Some(LocalSymbolInfo {
                name: name.to_string(),
                ty: ty.clone(),
                kind,
            });
        }
    }

    pub fn visit_program(&mut self, program: &Program) {
        // Search through functions
        for func in &program.functions {
            self.visit_function(func);
            if self.found_symbol.is_some() {
                return;
            }
        }

        // Search through classes
        for class in &program.classes {
            for method in &class.methods {
                self.visit_function(method);
                if self.found_symbol.is_some() {
                    return;
                }
            }
        }

        // Search test blocks
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                self.visit_function(func);
                if self.found_symbol.is_some() {
                    return;
                }
            }
        }

        // Search bench blocks
        for bench_block in &program.bench_blocks {
            for func in &bench_block.functions {
                self.visit_function(func);
                if self.found_symbol.is_some() {
                    return;
                }
            }
        }
    }

    fn visit_function(&mut self, func: &Function) {
        // Check if cursor is in function body
        if func.body.span.start > self.target_offset || self.target_offset > func.body.span.end {
            return; // Not in this function
        }

        // Check parameters first - collect all parameters
        let mut param_map: Vec<(String, Type)> = Vec::new();
        for param in &func.params {
            if param.name != "self" {
                param_map.push((param.name.clone(), param.ty.clone()));
            }
        }

        // Visit the function body to collect local variables
        self.visit_block_for_locals(&func.body, &param_map);
    }

    fn visit_block_for_locals(&mut self, block: &Block, param_map: &[(String, Type)]) {
        // Collect all let/var declarations in this block
        let mut local_vars: Vec<(String, Type, LocalSymbolKind)> = Vec::new();

        for stmt in &block.statements {
            match stmt {
                Statement::Let { name, ty, span, .. } => {
                    local_vars.push((name.clone(), ty.clone(), LocalSymbolKind::LetVariable));
                    // Check if cursor is on the declaration itself
                    self.check_identifier_at_offset(span, name, ty, LocalSymbolKind::LetVariable);
                }
                Statement::Var { name, ty, span, .. } => {
                    local_vars.push((name.clone(), ty.clone(), LocalSymbolKind::VarVariable));
                    // Check if cursor is on the declaration itself
                    self.check_identifier_at_offset(span, name, ty, LocalSymbolKind::VarVariable);
                }
                _ => {}
            }
        }

        // Now check if cursor is on any identifier usage
        if self.found_symbol.is_none() {
            self.check_identifiers_in_block(block, param_map, &local_vars);
        }
    }

    fn check_identifiers_in_block(
        &mut self,
        block: &Block,
        param_map: &[(String, Type)],
        local_vars: &[(String, Type, LocalSymbolKind)],
    ) {
        for stmt in &block.statements {
            if self.found_symbol.is_some() {
                return;
            }
            self.check_statement_identifiers(stmt, param_map, local_vars);
        }
    }

    fn check_statement_identifiers(
        &mut self,
        stmt: &Statement,
        param_map: &[(String, Type)],
        local_vars: &[(String, Type, LocalSymbolKind)],
    ) {
        match stmt {
            Statement::Let { value, .. } | Statement::Var { value, .. } => {
                self.check_expression_identifiers(value, param_map, local_vars);
            }
            Statement::Expression(expr) => {
                self.check_expression_identifiers(expr, param_map, local_vars);
            }
            Statement::Return { value, .. } => {
                if let Some(expr) = value {
                    self.check_expression_identifiers(expr, param_map, local_vars);
                }
            }
            Statement::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                self.check_expression_identifiers(condition, param_map, local_vars);
                self.check_identifiers_in_block(then_branch, param_map, local_vars);
                if let Some(else_block) = else_branch {
                    self.check_identifiers_in_block(else_block, param_map, local_vars);
                }
            }
            Statement::While { condition, body, .. } => {
                self.check_expression_identifiers(condition, param_map, local_vars);
                self.check_identifiers_in_block(body, param_map, local_vars);
            }
            Statement::For { iterable, body, .. } => {
                self.check_expression_identifiers(iterable, param_map, local_vars);
                self.check_identifiers_in_block(body, param_map, local_vars);
            }
            Statement::Print { value, .. } => {
                self.check_expression_identifiers(value, param_map, local_vars);
            }
            Statement::Concurrent { body, .. } => {
                self.check_identifiers_in_block(body, param_map, local_vars);
            }
        }
    }

    fn check_expression_identifiers(
        &mut self,
        expr: &Expression,
        param_map: &[(String, Type)],
        local_vars: &[(String, Type, LocalSymbolKind)],
    ) {
        if self.found_symbol.is_some() {
            return;
        }

        match expr {
            Expression::Identifier { name, span } => {
                // Check if this identifier is at the cursor position
                if span.start <= self.target_offset && self.target_offset <= span.end {
                    // Check local variables first
                    for (var_name, var_ty, var_kind) in local_vars {
                        if var_name == name {
                            self.found_symbol = Some(LocalSymbolInfo {
                                name: name.clone(),
                                ty: var_ty.clone(),
                                kind: var_kind.clone(),
                            });
                            return;
                        }
                    }

                    // Check parameters
                    for (param_name, param_ty) in param_map {
                        if param_name == name {
                            self.found_symbol = Some(LocalSymbolInfo {
                                name: name.clone(),
                                ty: param_ty.clone(),
                                kind: LocalSymbolKind::Parameter,
                            });
                            return;
                        }
                    }
                }
            }
            Expression::Binary { left, right, .. } => {
                self.check_expression_identifiers(left, param_map, local_vars);
                self.check_expression_identifiers(right, param_map, local_vars);
            }
            Expression::Unary { operand, .. } => {
                self.check_expression_identifiers(operand, param_map, local_vars);
            }
            Expression::Call { args, .. } => {
                for arg in args {
                    self.check_expression_identifiers(&arg.value, param_map, local_vars);
                }
            }
            Expression::MethodCall { object, args, .. } => {
                self.check_expression_identifiers(object, param_map, local_vars);
                for arg in args {
                    self.check_expression_identifiers(&arg.value, param_map, local_vars);
                }
            }
            Expression::Assignment { target, value, .. } => {
                self.check_expression_identifiers(target, param_map, local_vars);
                self.check_expression_identifiers(value, param_map, local_vars);
            }
            Expression::Index { object, index, .. } => {
                self.check_expression_identifiers(object, param_map, local_vars);
                self.check_expression_identifiers(index, param_map, local_vars);
            }
            Expression::MemberAccess { object, .. } => {
                self.check_expression_identifiers(object, param_map, local_vars);
            }
            Expression::ConstructorCall { args, .. } => {
                for arg in args {
                    self.check_expression_identifiers(&arg.value, param_map, local_vars);
                }
            }
            Expression::EnumConstructor { args, .. } => {
                for arg in args {
                    self.check_expression_identifiers(&arg.value, param_map, local_vars);
                }
            }
            Expression::SuperCall { args, .. } => {
                for arg in args {
                    self.check_expression_identifiers(&arg.value, param_map, local_vars);
                }
            }
            Expression::Match { value, arms, .. } => {
                self.check_expression_identifiers(value, param_map, local_vars);
                for arm in arms {
                    self.check_expression_identifiers(&arm.body, param_map, local_vars);
                }
            }
            Expression::Try { expression, .. } => {
                self.check_expression_identifiers(expression, param_map, local_vars);
            }
            Expression::Range { start, end, .. } => {
                self.check_expression_identifiers(start, param_map, local_vars);
                self.check_expression_identifiers(end, param_map, local_vars);
            }
            Expression::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                self.check_expression_identifiers(condition, param_map, local_vars);
                self.check_expression_identifiers(then_branch, param_map, local_vars);
                if let Some(else_expr) = else_branch {
                    self.check_expression_identifiers(else_expr, param_map, local_vars);
                }
            }
            Expression::Cast { value, .. } => {
                self.check_expression_identifiers(value, param_map, local_vars);
            }
            Expression::Spawn { body, .. } => {
                self.check_expression_identifiers(body, param_map, local_vars);
            }
            Expression::Block(block) => {
                self.check_identifiers_in_block(block, param_map, local_vars);
            }
            Expression::Literal(_) | Expression::Self_ { .. } => {
                // No identifiers to check
            }
        }
    }
}
