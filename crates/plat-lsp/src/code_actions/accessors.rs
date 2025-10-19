use plat_ast::*;
use plat_lexer::Span;

/// Represents a class field that can have getter/setter methods generated
#[derive(Debug, Clone)]
pub struct GeneratableAccessor {
    pub class_name: String,
    pub field_name: String,
    pub field_type: Type,
    pub is_mutable: bool,  // var vs let
    pub insert_position: usize,  // Where to insert the method (after the last method or field)
}

/// Finds class fields that could have getter/setter methods generated
pub struct GetterSetterFinder {
    start_offset: usize,
    end_offset: usize,
    pub generatable_accessors: Vec<GeneratableAccessor>,
}

impl GetterSetterFinder {
    pub fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            generatable_accessors: Vec::new(),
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
        // Check each field
        for field in &class.fields {
            // Check if the field is in the requested range
            if !self.check_range(&field.span) {
                continue;
            }

            // Determine where to insert the new method
            // Insert after the last method, or after the last field if no methods
            let insert_position = if !class.methods.is_empty() {
                // Insert after the last method
                class.methods.last().unwrap().span.end
            } else if !class.fields.is_empty() {
                // Insert after the last field
                class.fields.last().unwrap().span.end
            } else {
                // Empty class - shouldn't happen
                continue;
            };

            self.generatable_accessors.push(GeneratableAccessor {
                class_name: class.name.clone(),
                field_name: field.name.clone(),
                field_type: field.ty.clone(),
                is_mutable: field.is_mutable,
                insert_position,
            });
        }
    }
}
