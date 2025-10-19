use plat_ast::*;
use plat_lexer::Span;
use std::collections::HashMap;

/// Information about a missing virtual method that should be implemented
#[derive(Debug, Clone)]
pub struct MissingVirtualMethod {
    pub class_name: String,
    pub method_name: String,
    pub method: Function,  // The virtual method from parent class
    pub insert_position: usize,  // Byte offset where to insert the method
}

/// Finds classes that are missing implementations of virtual methods from parent class
pub struct MissingVirtualMethodsFinder {
    start_offset: usize,
    end_offset: usize,
    pub missing_methods: Vec<MissingVirtualMethod>,
    // Cache of all classes for parent lookups
    all_classes: HashMap<String, ClassDecl>,
}

impl MissingVirtualMethodsFinder {
    pub fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            missing_methods: Vec::new(),
            all_classes: HashMap::new(),
        }
    }

    fn check_range(&self, span: &Span) -> bool {
        // Check if the span overlaps with the requested range
        span.start <= self.end_offset && span.end >= self.start_offset
    }

    pub fn visit_program(&mut self, program: &Program) {
        // First pass: collect all classes
        for class in &program.classes {
            self.all_classes.insert(class.name.clone(), class.clone());
        }

        // Second pass: check for missing virtual methods
        for class in &program.classes {
            self.visit_class(class);
        }
    }

    fn visit_class(&mut self, class: &ClassDecl) {
        // Only process classes that are in the requested range
        if !self.check_range(&class.span) {
            return;
        }

        // Only process classes that extend a parent
        let Some(ref parent_name) = class.parent_class else {
            return;
        };

        // Look up the parent class
        let Some(parent_class) = self.all_classes.get(parent_name) else {
            return;
        };

        // Collect all virtual methods from parent class
        let virtual_methods: Vec<_> = parent_class
            .methods
            .iter()
            .filter(|m| m.is_virtual)
            .collect();

        if virtual_methods.is_empty() {
            return;
        }

        // Collect method names that are already implemented in this class
        let implemented_methods: std::collections::HashSet<_> = class
            .methods
            .iter()
            .map(|m| m.name.as_str())
            .collect();

        // Find virtual methods that are not implemented
        for virtual_method in virtual_methods {
            if !implemented_methods.contains(virtual_method.name.as_str()) {
                // This virtual method is not overridden
                // Find where to insert it (after existing methods or fields)
                let insert_position = if let Some(last_method) = class.methods.last() {
                    last_method.span.end
                } else if let Some(last_field) = class.fields.last() {
                    last_field.span.end
                } else {
                    // No methods or fields - would insert after class name
                    // This is tricky, so skip for now
                    continue;
                };

                self.missing_methods.push(MissingVirtualMethod {
                    class_name: class.name.clone(),
                    method_name: virtual_method.name.clone(),
                    method: virtual_method.clone(),
                    insert_position,
                });
            }
        }
    }
}
