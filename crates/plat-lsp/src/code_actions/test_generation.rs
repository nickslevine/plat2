use plat_ast::*;
use plat_lexer::Span;

/// Information about a function that can have a test generated
#[derive(Debug, Clone)]
pub struct TestableFunction {
    pub function_name: String,
    pub function: Function,
    pub insert_position: usize,  // Where to insert the test block (after the function)
}

/// Finds public functions that could have tests generated
pub struct TestGeneratorFinder {
    pub start_offset: usize,
    pub end_offset: usize,
    pub testable_functions: Vec<TestableFunction>,
}

impl TestGeneratorFinder {
    pub fn new(start_offset: usize, end_offset: usize) -> Self {
        Self {
            start_offset,
            end_offset,
            testable_functions: Vec::new(),
        }
    }

    fn check_range(&self, span: &Span) -> bool {
        // Check if the span overlaps with the requested range
        span.start <= self.end_offset && span.end >= self.start_offset
    }

    pub fn visit_program(&mut self, program: &Program) {
        // Find all public functions (not in test blocks) that could have tests
        for func in &program.functions {
            // Skip if not in range
            if !self.check_range(&func.span) {
                continue;
            }

            // Skip if function name starts with test_ (already a test)
            if func.name.starts_with("test_") {
                continue;
            }

            // Skip main function
            if func.name == "main" {
                continue;
            }

            // Only generate tests for public functions
            if !func.is_public {
                continue;
            }

            // Add to testable functions
            self.testable_functions.push(TestableFunction {
                function_name: func.name.clone(),
                function: func.clone(),
                insert_position: func.span.end,
            });
        }
    }
}
