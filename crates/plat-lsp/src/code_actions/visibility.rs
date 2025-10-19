use plat_ast::*;
use plat_lexer::Span;

/// Find private symbols (functions, classes, enums) that could be made public
pub struct PrivateSymbolFinder {
    start_offset: usize,
    end_offset: usize,
    pub private_functions: Vec<(String, Span)>,  // (name, span)
    pub private_classes: Vec<(String, Span)>,    // (name, span)
    pub private_enums: Vec<(String, Span)>,      // (name, span)
}

impl PrivateSymbolFinder {
    pub fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            private_functions: Vec::new(),
            private_classes: Vec::new(),
            private_enums: Vec::new(),
        }
    }

    fn check_range(&self, span: &Span) -> bool {
        // Check if the span overlaps with the requested range
        span.start <= self.end_offset && span.end >= self.start_offset
    }

    pub fn visit_program(&mut self, program: &Program) {
        // Check top-level functions
        for func in &program.functions {
            if !func.is_public && self.check_range(&func.span) {
                self.private_functions.push((func.name.clone(), func.span.clone()));
            }
        }

        // Check classes
        for class in &program.classes {
            if !class.is_public && self.check_range(&class.span) {
                self.private_classes.push((class.name.clone(), class.span.clone()));
            }
        }

        // Check enums
        for enum_decl in &program.enums {
            if !enum_decl.is_public && self.check_range(&enum_decl.span) {
                self.private_enums.push((enum_decl.name.clone(), enum_decl.span.clone()));
            }
        }
    }
}
