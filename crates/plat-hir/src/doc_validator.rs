/// Documentation validation pass
///
/// Validates documentation comments for:
/// - Structure and formatting
/// - Content quality
/// - Cross-references (future)
/// - Parameter documentation (future)

use plat_ast::*;
use plat_diags::Diagnostic;
use plat_lexer::Span;

/// Result of documentation validation
#[derive(Debug, Clone)]
pub struct ValidationResult {
    /// Warnings found during validation
    pub warnings: Vec<Diagnostic>,
    /// Errors found during validation (currently unused, but reserved for future strict mode)
    pub errors: Vec<Diagnostic>,
}

impl ValidationResult {
    pub fn new() -> Self {
        Self {
            warnings: Vec::new(),
            errors: Vec::new(),
        }
    }

    pub fn add_warning(&mut self, warning: Diagnostic) {
        self.warnings.push(warning);
    }

    pub fn add_error(&mut self, error: Diagnostic) {
        self.errors.push(error);
    }

    pub fn has_issues(&self) -> bool {
        !self.warnings.is_empty() || !self.errors.is_empty()
    }

    pub fn is_empty(&self) -> bool {
        !self.has_issues()
    }
}

/// Documentation validator
pub struct DocValidator {
    filename: String,
    warnings: Vec<Diagnostic>,
    errors: Vec<Diagnostic>,
}

impl DocValidator {
    pub fn new(filename: String) -> Self {
        Self {
            filename,
            warnings: Vec::new(),
            errors: Vec::new(),
        }
    }

    /// Validate all documentation in a program
    pub fn validate_program(filename: String, program: &Program) -> ValidationResult {
        let mut validator = Self::new(filename);

        // Validate module-level documentation
        if let Some(ref module_decl) = program.module_decl {
            if let Some(ref module_doc) = module_decl.module_doc {
                validator.validate_doc_content(module_doc, module_decl.span, "module");
            }
        }

        // Validate type aliases
        for alias in &program.type_aliases {
            if let Some(ref doc) = alias.doc {
                validator.validate_doc_content(doc, alias.span, "type alias");
            }
        }

        // Validate newtypes
        for newtype in &program.newtypes {
            if let Some(ref doc) = newtype.doc {
                validator.validate_doc_content(doc, newtype.span, "newtype");
            }
        }

        // Validate functions
        for func in &program.functions {
            validator.validate_function_doc(func);
        }

        // Validate enums
        for enum_decl in &program.enums {
            validator.validate_enum_doc(enum_decl);
        }

        // Validate classes
        for class in &program.classes {
            validator.validate_class_doc(class);
        }

        // Validate test block functions
        for test_block in &program.test_blocks {
            for func in &test_block.functions {
                validator.validate_function_doc(func);
            }
        }

        // Validate bench block functions
        for bench_block in &program.bench_blocks {
            for func in &bench_block.functions {
                validator.validate_function_doc(func);
            }
        }

        ValidationResult {
            warnings: validator.warnings,
            errors: validator.errors,
        }
    }

    /// Validate function documentation
    fn validate_function_doc(&mut self, func: &Function) {
        if let Some(ref doc) = func.doc {
            self.validate_doc_content(doc, func.span, "function");

            // TODO: Future enhancement - validate parameter documentation
            // Check if all parameters are documented
            // Check if documented parameters match actual parameters
        }
    }

    /// Validate class documentation
    fn validate_class_doc(&mut self, class: &ClassDecl) {
        if let Some(ref doc) = class.doc {
            self.validate_doc_content(doc, class.span, "class");
        }

        // Validate field documentation
        for field in &class.fields {
            if let Some(ref doc) = field.doc {
                self.validate_doc_content(doc, field.span, "field");
            }
        }

        // Validate method documentation
        for method in &class.methods {
            if let Some(ref doc) = method.doc {
                self.validate_doc_content(doc, method.span, "method");
            }
        }
    }

    /// Validate enum documentation
    fn validate_enum_doc(&mut self, enum_decl: &EnumDecl) {
        if let Some(ref doc) = enum_decl.doc {
            self.validate_doc_content(doc, enum_decl.span, "enum");
        }

        // Validate variant documentation
        for variant in &enum_decl.variants {
            if let Some(ref doc) = variant.doc {
                self.validate_doc_content(doc, variant.span, "enum variant");
            }
        }
    }

    /// Validate the content of a documentation comment
    fn validate_doc_content(&mut self, doc: &str, span: Span, item_kind: &str) {
        // Check for completely empty documentation (just whitespace)
        if doc.trim().is_empty() {
            self.warnings.push(
                Diagnostic::syntax_error(
                    self.filename.clone(),
                    span,
                    format!("Empty documentation comment for {}", item_kind),
                )
                .with_label("documentation is empty")
                .with_help("Provide meaningful documentation or remove the comment"),
            );
            return;
        }

        // Check for very short documentation (less than 3 characters after trimming)
        let trimmed = doc.trim();
        if trimmed.len() < 3 {
            self.warnings.push(
                Diagnostic::syntax_error(
                    self.filename.clone(),
                    span,
                    format!("Documentation for {} is too short", item_kind),
                )
                .with_label("documentation is too brief")
                .with_help("Provide more detailed documentation"),
            );
            return; // Don't check for other issues if it's extremely short
        }

        // Check for documentation that's just a single word (likely not helpful)
        if !trimmed.contains(char::is_whitespace) && trimmed.len() < 20 {
            self.warnings.push(
                Diagnostic::syntax_error(
                    self.filename.clone(),
                    span,
                    format!("Documentation for {} may be too brief", item_kind),
                )
                .with_label("consider adding more detail")
                .with_help(format!("Explain what this {} does and how to use it", item_kind)),
            );
        }

        // TODO: Future enhancements
        // - Check for broken cross-references (@see, links)
        // - Validate code examples (if we add them)
        // - Check for parameter documentation matching function signature
        // - Spell checking (optional)
        // - Grammar checking (optional)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_span(start: usize, end: usize) -> Span {
        Span { start, end }
    }

    #[test]
    fn test_empty_doc_warning() {
        let func = Function {
            span: make_span(0, 10),
            name: "test_func".to_string(),
            doc: Some("   ".to_string()), // Empty (just whitespace)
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

        let result = DocValidator::validate_program("test.plat".to_string(), &program);

        assert_eq!(result.warnings.len(), 1);
        assert!(result.warnings[0].message.contains("Empty documentation"));
    }

    #[test]
    fn test_short_doc_warning() {
        let func = Function {
            span: make_span(0, 10),
            name: "test_func".to_string(),
            doc: Some("Hi".to_string()), // Too short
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

        let result = DocValidator::validate_program("test.plat".to_string(), &program);

        assert_eq!(result.warnings.len(), 1);
        assert!(result.warnings[0].message.contains("too short") || result.warnings[0].message.contains("too brief"));
    }

    #[test]
    fn test_good_doc_no_warnings() {
        let func = Function {
            span: make_span(0, 10),
            name: "test_func".to_string(),
            doc: Some("This is a comprehensive documentation comment that explains what the function does.".to_string()),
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

        let result = DocValidator::validate_program("test.plat".to_string(), &program);

        assert!(result.is_empty());
    }

    #[test]
    fn test_class_field_doc_validation() {
        let field = FieldDecl {
            span: make_span(5, 10),
            name: "count".to_string(),
            doc: Some("x".to_string()), // Too short
            ty: Type::Int32(make_span(5, 10)),
            is_public: false,
            is_mutable: false,
        };

        let class = ClassDecl {
            span: make_span(0, 50),
            name: "Counter".to_string(),
            doc: Some("A counter class".to_string()), // Good doc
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

        let result = DocValidator::validate_program("test.plat".to_string(), &program);

        // Should have warning for short field doc, but not for class doc
        assert_eq!(result.warnings.len(), 1);
        assert!(result.warnings[0].message.contains("field"));
    }

    #[test]
    fn test_enum_variant_doc_validation() {
        let variant1 = EnumVariant {
            span: make_span(10, 15),
            name: "Some".to_string(),
            doc: Some("   ".to_string()), // Empty
            fields: vec![Type::Int32(make_span(10, 15))],
        };

        let variant2 = EnumVariant {
            span: make_span(20, 25),
            name: "None".to_string(),
            doc: Some("Represents absence of a value".to_string()), // Good
            fields: Vec::new(),
        };

        let enum_decl = EnumDecl {
            span: make_span(0, 50),
            name: "MyOption".to_string(),
            doc: Some("An optional value type".to_string()), // Good
            is_public: true,
            type_params: Vec::new(),
            variants: vec![variant1, variant2],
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

        let result = DocValidator::validate_program("test.plat".to_string(), &program);

        // Should have warning for empty variant doc
        assert_eq!(result.warnings.len(), 1);
        assert!(result.warnings[0].message.contains("Empty"));
    }

    #[test]
    fn test_module_doc_validation() {
        let module_decl = ModuleDecl {
            span: make_span(0, 50),
            path: vec!["test".to_string()],
            module_doc: Some("m".to_string()), // Too short
        };

        let program = Program {
            module_decl: Some(module_decl),
            use_decls: Vec::new(),
            type_aliases: Vec::new(),
            newtypes: Vec::new(),
            test_blocks: Vec::new(),
            bench_blocks: Vec::new(),
            functions: Vec::new(),
            enums: Vec::new(),
            classes: Vec::new(),
        };

        let result = DocValidator::validate_program("test.plat".to_string(), &program);

        assert_eq!(result.warnings.len(), 1);
        assert!(result.warnings[0].message.contains("module"));
    }

    #[test]
    fn test_no_doc_no_warnings() {
        // Validation only checks EXISTING docs, not missing ones (that's a separate lint)
        let func = Function {
            span: make_span(0, 10),
            name: "test_func".to_string(),
            doc: None, // No doc comment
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

        let result = DocValidator::validate_program("test.plat".to_string(), &program);

        // No warnings - we don't check for MISSING docs here
        assert!(result.is_empty());
    }
}
