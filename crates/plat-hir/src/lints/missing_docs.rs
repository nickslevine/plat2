/// Missing documentation lint pass
///
/// Warns when public APIs lack documentation comments.
/// Private items may have documentation without warnings.

use plat_ast::*;
use plat_diags::Diagnostic;
use plat_lexer::Span;

/// Result of missing documentation linting
#[derive(Debug, Clone)]
pub struct LintResult {
    /// Warnings found during linting
    pub warnings: Vec<Diagnostic>,
}

impl LintResult {
    pub fn new() -> Self {
        Self {
            warnings: Vec::new(),
        }
    }

    pub fn add_warning(&mut self, warning: Diagnostic) {
        self.warnings.push(warning);
    }

    pub fn has_warnings(&self) -> bool {
        !self.warnings.is_empty()
    }

    pub fn is_empty(&self) -> bool {
        self.warnings.is_empty()
    }
}

/// Missing documentation linter
pub struct MissingDocsLinter {
    filename: String,
    warnings: Vec<Diagnostic>,
}

impl MissingDocsLinter {
    pub fn new(filename: String) -> Self {
        Self {
            filename,
            warnings: Vec::new(),
        }
    }

    /// Lint all documentation in a program
    pub fn lint_program(filename: String, program: &Program) -> LintResult {
        let mut linter = Self::new(filename);

        // Lint type aliases
        for alias in &program.type_aliases {
            if alias.is_public && alias.doc.is_none() {
                linter.warn_missing_doc("type alias", &alias.name, alias.span);
            }
        }

        // Lint newtypes
        for newtype in &program.newtypes {
            if newtype.is_public && newtype.doc.is_none() {
                linter.warn_missing_doc("newtype", &newtype.name, newtype.span);
            }
        }

        // Lint functions (excluding test and bench functions)
        for func in &program.functions {
            if func.is_public && func.doc.is_none() && !func.name.starts_with("test_") {
                linter.warn_missing_doc("function", &func.name, func.span);
            }
        }

        // Lint enums
        for enum_decl in &program.enums {
            linter.lint_enum(enum_decl);
        }

        // Lint classes
        for class in &program.classes {
            linter.lint_class(class);
        }

        // Note: We don't lint test block or bench block functions,
        // as documentation is optional for tests/benchmarks

        LintResult {
            warnings: linter.warnings,
        }
    }

    /// Lint enum documentation
    fn lint_enum(&mut self, enum_decl: &EnumDecl) {
        // Check enum itself
        if enum_decl.is_public && enum_decl.doc.is_none() {
            self.warn_missing_doc("enum", &enum_decl.name, enum_decl.span);
        }

        // Check variants (only if the enum itself is public)
        if enum_decl.is_public {
            for variant in &enum_decl.variants {
                if variant.doc.is_none() {
                    self.warn_missing_doc(
                        "enum variant",
                        &format!("{}::{}", enum_decl.name, variant.name),
                        variant.span,
                    );
                }
            }
        }
    }

    /// Lint class documentation
    fn lint_class(&mut self, class: &ClassDecl) {
        // Check class itself
        if class.is_public && class.doc.is_none() {
            self.warn_missing_doc("class", &class.name, class.span);
        }

        // Check fields (only public fields need docs)
        for field in &class.fields {
            if field.is_public && field.doc.is_none() {
                self.warn_missing_doc(
                    "field",
                    &format!("{}.{}", class.name, field.name),
                    field.span,
                );
            }
        }

        // Check methods (only public methods need docs)
        for method in &class.methods {
            if method.is_public && method.doc.is_none() && !method.name.starts_with("test_") {
                self.warn_missing_doc(
                    "method",
                    &format!("{}.{}", class.name, method.name),
                    method.span,
                );
            }
        }
    }

    /// Emit a warning for missing documentation
    fn warn_missing_doc(&mut self, item_kind: &str, item_name: &str, span: Span) {
        self.warnings.push(
            Diagnostic::syntax_error(
                self.filename.clone(),
                span,
                format!("Public {} `{}` is missing documentation", item_kind, item_name),
            )
            .with_label("missing documentation")
            .with_help(format!(
                "Add documentation with `/// ...` above the {}",
                item_kind
            )),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_span(start: usize, end: usize) -> Span {
        Span { start, end }
    }

    #[test]
    fn test_public_function_missing_docs() {
        let func = Function {
            span: make_span(0, 10),
            name: "public_func".to_string(),
            doc: None, // Missing documentation
            is_public: true,
            is_virtual: false,
            is_override: false,
            is_static: false,
            is_mutable: false,
            type_params: Vec::new(),
            params: Vec::new(),
            return_type: None,
            body: Block {
                statements: Vec::new(),
                span: make_span(0, 10),
            },
        };

        let program = Program {
            module_decl: None,
            use_decls: Vec::new(),
            type_aliases: Vec::new(),
            newtypes: Vec::new(),
            test_blocks: Vec::new(),
            bench_blocks: Vec::new(),
            functions: vec![func],
            enums: Vec::new(),
            classes: Vec::new(),
        };

        let result = MissingDocsLinter::lint_program("test.plat".to_string(), &program);

        assert_eq!(result.warnings.len(), 1);
        assert!(result.warnings[0].message.contains("Public function `public_func` is missing documentation"));
    }

    #[test]
    fn test_private_function_no_warning() {
        let func = Function {
            span: make_span(0, 10),
            name: "private_func".to_string(),
            doc: None, // Missing documentation, but private
            is_public: false,
            is_virtual: false,
            is_override: false,
            is_static: false,
            is_mutable: false,
            type_params: Vec::new(),
            params: Vec::new(),
            return_type: None,
            body: Block {
                statements: Vec::new(),
                span: make_span(0, 10),
            },
        };

        let program = Program {
            module_decl: None,
            use_decls: Vec::new(),
            type_aliases: Vec::new(),
            newtypes: Vec::new(),
            test_blocks: Vec::new(),
            bench_blocks: Vec::new(),
            functions: vec![func],
            enums: Vec::new(),
            classes: Vec::new(),
        };

        let result = MissingDocsLinter::lint_program("test.plat".to_string(), &program);

        assert!(result.is_empty()); // No warning for private function
    }

    #[test]
    fn test_public_function_with_docs_no_warning() {
        let func = Function {
            span: make_span(0, 10),
            name: "public_func".to_string(),
            doc: Some("This function does something useful.".to_string()),
            is_public: true,
            is_virtual: false,
            is_override: false,
            is_static: false,
            is_mutable: false,
            type_params: Vec::new(),
            params: Vec::new(),
            return_type: None,
            body: Block {
                statements: Vec::new(),
                span: make_span(0, 10),
            },
        };

        let program = Program {
            module_decl: None,
            use_decls: Vec::new(),
            type_aliases: Vec::new(),
            newtypes: Vec::new(),
            test_blocks: Vec::new(),
            bench_blocks: Vec::new(),
            functions: vec![func],
            enums: Vec::new(),
            classes: Vec::new(),
        };

        let result = MissingDocsLinter::lint_program("test.plat".to_string(), &program);

        assert!(result.is_empty()); // No warning when docs are present
    }

    #[test]
    fn test_public_class_missing_docs() {
        let class = ClassDecl {
            span: make_span(0, 50),
            name: "MyClass".to_string(),
            doc: None, // Missing documentation
            is_public: true,
            type_params: Vec::new(),
            parent_class: None,
            parent_class_type_args: Vec::new(),
            fields: Vec::new(),
            methods: Vec::new(),
        };

        let program = Program {
            module_decl: None,
            use_decls: Vec::new(),
            type_aliases: Vec::new(),
            newtypes: Vec::new(),
            test_blocks: Vec::new(),
            bench_blocks: Vec::new(),
            functions: Vec::new(),
            enums: Vec::new(),
            classes: vec![class],
        };

        let result = MissingDocsLinter::lint_program("test.plat".to_string(), &program);

        assert_eq!(result.warnings.len(), 1);
        assert!(result.warnings[0].message.contains("Public class `MyClass` is missing documentation"));
    }

    #[test]
    fn test_public_enum_missing_docs() {
        let enum_decl = EnumDecl {
            span: make_span(0, 50),
            name: "Status".to_string(),
            doc: None, // Missing documentation
            is_public: true,
            type_params: Vec::new(),
            variants: vec![
                EnumVariant {
                    span: make_span(10, 15),
                    name: "Active".to_string(),
                    doc: None,
                    fields: Vec::new(),
                },
                EnumVariant {
                    span: make_span(20, 25),
                    name: "Inactive".to_string(),
                    doc: Some("Not active".to_string()), // Has docs
                    fields: Vec::new(),
                },
            ],
            methods: Vec::new(),
        };

        let program = Program {
            module_decl: None,
            use_decls: Vec::new(),
            type_aliases: Vec::new(),
            newtypes: Vec::new(),
            test_blocks: Vec::new(),
            bench_blocks: Vec::new(),
            functions: Vec::new(),
            enums: vec![enum_decl],
            classes: Vec::new(),
        };

        let result = MissingDocsLinter::lint_program("test.plat".to_string(), &program);

        // Should warn about:
        // 1. The enum itself
        // 2. The "Active" variant (missing docs)
        // "Inactive" should not warn (has docs)
        assert_eq!(result.warnings.len(), 2);
        assert!(result.warnings[0].message.contains("Public enum `Status` is missing documentation"));
        assert!(result.warnings[1].message.contains("Public enum variant `Status::Active` is missing documentation"));
    }

    #[test]
    fn test_public_field_missing_docs() {
        let field = FieldDecl {
            span: make_span(5, 10),
            name: "count".to_string(),
            doc: None, // Missing documentation
            ty: Type::Int32(make_span(5, 10)),
            is_public: true,
            is_mutable: false,
        };

        let class = ClassDecl {
            span: make_span(0, 50),
            name: "Counter".to_string(),
            doc: Some("A counter class".to_string()), // Has docs
            is_public: true,
            type_params: Vec::new(),
            parent_class: None,
            parent_class_type_args: Vec::new(),
            fields: vec![field],
            methods: Vec::new(),
        };

        let program = Program {
            module_decl: None,
            use_decls: Vec::new(),
            type_aliases: Vec::new(),
            newtypes: Vec::new(),
            test_blocks: Vec::new(),
            bench_blocks: Vec::new(),
            functions: Vec::new(),
            enums: Vec::new(),
            classes: vec![class],
        };

        let result = MissingDocsLinter::lint_program("test.plat".to_string(), &program);

        assert_eq!(result.warnings.len(), 1);
        assert!(result.warnings[0].message.contains("Public field `Counter.count` is missing documentation"));
    }

    #[test]
    fn test_private_field_no_warning() {
        let field = FieldDecl {
            span: make_span(5, 10),
            name: "internal_count".to_string(),
            doc: None, // Missing documentation, but private
            ty: Type::Int32(make_span(5, 10)),
            is_public: false,
            is_mutable: false,
        };

        let class = ClassDecl {
            span: make_span(0, 50),
            name: "Counter".to_string(),
            doc: Some("A counter class".to_string()),
            is_public: true,
            type_params: Vec::new(),
            parent_class: None,
            parent_class_type_args: Vec::new(),
            fields: vec![field],
            methods: Vec::new(),
        };

        let program = Program {
            module_decl: None,
            use_decls: Vec::new(),
            type_aliases: Vec::new(),
            newtypes: Vec::new(),
            test_blocks: Vec::new(),
            bench_blocks: Vec::new(),
            functions: Vec::new(),
            enums: Vec::new(),
            classes: vec![class],
        };

        let result = MissingDocsLinter::lint_program("test.plat".to_string(), &program);

        assert!(result.is_empty()); // No warning for private field
    }

    #[test]
    fn test_type_alias_missing_docs() {
        let alias = TypeAlias {
            span: make_span(0, 20),
            name: "StringList".to_string(),
            doc: None, // Missing documentation
            is_public: true,
            ty: Type::String(make_span(0, 20)),
        };

        let program = Program {
            module_decl: None,
            use_decls: Vec::new(),
            type_aliases: vec![alias],
            newtypes: Vec::new(),
            test_blocks: Vec::new(),
            bench_blocks: Vec::new(),
            functions: Vec::new(),
            enums: Vec::new(),
            classes: Vec::new(),
        };

        let result = MissingDocsLinter::lint_program("test.plat".to_string(), &program);

        assert_eq!(result.warnings.len(), 1);
        assert!(result.warnings[0].message.contains("Public type alias `StringList` is missing documentation"));
    }

    #[test]
    fn test_newtype_missing_docs() {
        let newtype = NewtypeDecl {
            span: make_span(0, 20),
            name: "UserId".to_string(),
            doc: None, // Missing documentation
            is_public: true,
            underlying_type: Type::Int32(make_span(0, 20)),
        };

        let program = Program {
            module_decl: None,
            use_decls: Vec::new(),
            type_aliases: Vec::new(),
            newtypes: vec![newtype],
            test_blocks: Vec::new(),
            bench_blocks: Vec::new(),
            functions: Vec::new(),
            enums: Vec::new(),
            classes: Vec::new(),
        };

        let result = MissingDocsLinter::lint_program("test.plat".to_string(), &program);

        assert_eq!(result.warnings.len(), 1);
        assert!(result.warnings[0].message.contains("Public newtype `UserId` is missing documentation"));
    }

    #[test]
    fn test_test_function_no_warning() {
        // Test functions don't require documentation
        let func = Function {
            span: make_span(0, 10),
            name: "test_something".to_string(),
            doc: None,
            is_public: true,
            is_virtual: false,
            is_override: false,
            is_static: false,
            is_mutable: false,
            type_params: Vec::new(),
            params: Vec::new(),
            return_type: None,
            body: Block {
                statements: Vec::new(),
                span: make_span(0, 10),
            },
        };

        let program = Program {
            module_decl: None,
            use_decls: Vec::new(),
            type_aliases: Vec::new(),
            newtypes: Vec::new(),
            test_blocks: Vec::new(),
            bench_blocks: Vec::new(),
            functions: vec![func],
            enums: Vec::new(),
            classes: Vec::new(),
        };

        let result = MissingDocsLinter::lint_program("test.plat".to_string(), &program);

        assert!(result.is_empty()); // No warning for test functions
    }
}
