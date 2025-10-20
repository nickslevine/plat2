use plat_docs::{generate_docs, DocFormat};
use tempfile::TempDir;
use std::fs;

// Helper to create a test program with documentation
fn test_program_simple() -> &'static str {
    r#"
/// A simple greeting function
pub fn greet(value: String) -> String {
    return value;
}

/// A class representing a person
pub class Person {
    /// The person's name
    pub let name: String;

    /// Creates a new person
    pub fn init(name: String) {
        self.name = name;
    }
}

/// Status enumeration
pub enum Status {
    /// Everything is okay
    Ok,
    /// An error occurred
    Error(String),
}
    "#
}

fn test_program_comprehensive() -> &'static str {
    r#"
//! This is a module for testing documentation generation

mod test::sample;

/// Type alias for identifiers
pub type Id = Int32;

/// A newtype wrapping an integer
pub newtype UserId = Int32;

/// Generic class with type parameter
pub class Container<T> {
    /// The contained value
    pub let value: T;
}

/// Generic enumeration
pub enum Option<T> {
    /// No value
    None,
    /// Some value
    Some(T),
}
    "#
}

#[test]
fn test_extract_function_docs() {
    let source = test_program_simple();
    let parser = plat_parser::Parser::new(source).unwrap();
    let program = parser.parse().unwrap();

    assert_eq!(program.functions.len(), 1);
    assert_eq!(program.functions[0].name, "greet");
    assert_eq!(program.functions[0].doc.as_deref(), Some("A simple greeting function"));
    assert!(program.functions[0].is_public);
}

#[test]
fn test_extract_class_docs() {
    let source = test_program_simple();
    let parser = plat_parser::Parser::new(source).unwrap();
    let program = parser.parse().unwrap();

    assert_eq!(program.classes.len(), 1);
    assert_eq!(program.classes[0].name, "Person");
    assert_eq!(program.classes[0].doc.as_deref(), Some("A class representing a person"));
    assert!(program.classes[0].is_public);

    // Check field docs
    assert_eq!(program.classes[0].fields.len(), 1);
    assert_eq!(program.classes[0].fields[0].doc.as_deref(), Some("The person's name"));

    // Check method docs
    assert_eq!(program.classes[0].methods.len(), 1);
    assert_eq!(program.classes[0].methods[0].doc.as_deref(), Some("Creates a new person"));
}

#[test]
fn test_extract_enum_docs() {
    let source = test_program_simple();
    let parser = plat_parser::Parser::new(source).unwrap();
    let program = parser.parse().unwrap();

    assert_eq!(program.enums.len(), 1);
    assert_eq!(program.enums[0].name, "Status");
    assert_eq!(program.enums[0].doc.as_deref(), Some("Status enumeration"));
    assert!(program.enums[0].is_public);

    // Check variant docs
    assert_eq!(program.enums[0].variants.len(), 2);
    assert_eq!(program.enums[0].variants[0].doc.as_deref(), Some("Everything is okay"));
    assert_eq!(program.enums[0].variants[1].doc.as_deref(), Some("An error occurred"));
}

#[test]
fn test_generate_markdown_docs() {
    let source = test_program_simple();
    let parser = plat_parser::Parser::new(source).unwrap();
    let program = parser.parse().unwrap();

    let temp_dir = TempDir::new().unwrap();
    let result = generate_docs(&program, temp_dir.path(), DocFormat::Markdown);
    assert!(result.is_ok());

    // Check that README.md was generated
    let readme_path = temp_dir.path().join("README.md");
    assert!(readme_path.exists());

    // Check content
    let content = fs::read_to_string(&readme_path).unwrap();
    assert!(content.contains("# Documentation"));
    assert!(content.contains("greet"));
    assert!(content.contains("A simple greeting function"));
    assert!(content.contains("Person"));
    assert!(content.contains("A class representing a person"));
    assert!(content.contains("Status"));
    assert!(content.contains("Status enumeration"));
}

#[test]
fn test_generate_html_docs() {
    let source = test_program_simple();
    let parser = plat_parser::Parser::new(source).unwrap();
    let program = parser.parse().unwrap();

    let temp_dir = TempDir::new().unwrap();
    let result = generate_docs(&program, temp_dir.path(), DocFormat::Html);
    assert!(result.is_ok());

    // Check that index.html was generated
    let index_path = temp_dir.path().join("index.html");
    assert!(index_path.exists());

    // Check content
    let content = fs::read_to_string(&index_path).unwrap();
    assert!(content.contains("<!DOCTYPE html>"));
    assert!(content.contains("<title>Plat Documentation</title>"));
    assert!(content.contains("greet"));
    assert!(content.contains("A simple greeting function"));
    assert!(content.contains("Person"));
    assert!(content.contains("A class representing a person"));
    assert!(content.contains("Status"));
    assert!(content.contains("Status enumeration"));

    // Check that CSS is included
    assert!(content.contains("<style>"));
    assert!(content.contains("sidebar"));

    // Check that navigation is included
    assert!(content.contains("<nav"));
}

#[test]
fn test_module_doc_extraction() {
    let source = test_program_comprehensive();
    let parser = plat_parser::Parser::new(source).unwrap();
    let program = parser.parse().unwrap();

    assert!(program.module_decl.is_some());
    let module_decl = program.module_decl.as_ref().unwrap();
    assert_eq!(module_decl.module_doc.as_deref(), Some("This is a module for testing documentation generation"));
}

#[test]
fn test_type_alias_docs() {
    let source = test_program_comprehensive();
    let parser = plat_parser::Parser::new(source).unwrap();
    let program = parser.parse().unwrap();

    assert_eq!(program.type_aliases.len(), 1);
    assert_eq!(program.type_aliases[0].name, "Id");
    assert_eq!(program.type_aliases[0].doc.as_deref(), Some("Type alias for identifiers"));
}

#[test]
fn test_newtype_docs() {
    let source = test_program_comprehensive();
    let parser = plat_parser::Parser::new(source).unwrap();
    let program = parser.parse().unwrap();

    assert_eq!(program.newtypes.len(), 1);
    assert_eq!(program.newtypes[0].name, "UserId");
    assert_eq!(program.newtypes[0].doc.as_deref(), Some("A newtype wrapping an integer"));
}

#[test]
fn test_generic_class_docs() {
    let source = test_program_comprehensive();
    let parser = plat_parser::Parser::new(source).unwrap();
    let program = parser.parse().unwrap();

    let container_class = program.classes.iter().find(|c| c.name == "Container").unwrap();
    assert_eq!(container_class.doc.as_deref(), Some("Generic class with type parameter"));
    assert_eq!(container_class.type_params.len(), 1);
    assert_eq!(container_class.type_params[0], "T");
}

#[test]
fn test_generic_enum_docs() {
    let source = test_program_comprehensive();
    let parser = plat_parser::Parser::new(source).unwrap();
    let program = parser.parse().unwrap();

    let option_enum = program.enums.iter().find(|e| e.name == "Option").unwrap();
    assert_eq!(option_enum.doc.as_deref(), Some("Generic enumeration"));
    assert_eq!(option_enum.type_params.len(), 1);
    assert_eq!(option_enum.type_params[0], "T");
}

#[test]
fn test_markdown_with_module() {
    let source = test_program_comprehensive();
    let parser = plat_parser::Parser::new(source).unwrap();
    let program = parser.parse().unwrap();

    let temp_dir = TempDir::new().unwrap();
    let result = generate_docs(&program, temp_dir.path(), DocFormat::Markdown);
    assert!(result.is_ok());

    let readme_path = temp_dir.path().join("README.md");
    let content = fs::read_to_string(&readme_path).unwrap();

    // Should have module name in title
    assert!(content.contains("# Module `test::sample`"));

    // Should have module doc
    assert!(content.contains("This is a module for testing documentation generation"));
}

#[test]
fn test_html_with_module() {
    let source = test_program_comprehensive();
    let parser = plat_parser::Parser::new(source).unwrap();
    let program = parser.parse().unwrap();

    let temp_dir = TempDir::new().unwrap();
    let result = generate_docs(&program, temp_dir.path(), DocFormat::Html);
    assert!(result.is_ok());

    let index_path = temp_dir.path().join("index.html");
    let content = fs::read_to_string(&index_path).unwrap();

    // Should have module name in title
    assert!(content.contains("<title>test::sample - Plat Documentation</title>"));

    // Should have module doc
    assert!(content.contains("This is a module for testing documentation generation"));
}

#[test]
fn test_empty_program() {
    let source = "fn main() -> Int32 { return 0; }";
    let parser = plat_parser::Parser::new(source).unwrap();
    let program = parser.parse().unwrap();

    let temp_dir = TempDir::new().unwrap();

    // Should work with empty documentation
    let result = generate_docs(&program, temp_dir.path(), DocFormat::Markdown);
    assert!(result.is_ok());

    let result = generate_docs(&program, temp_dir.path(), DocFormat::Html);
    assert!(result.is_ok());
}

#[test]
fn test_no_public_items() {
    let source = r#"
        fn private_function() -> Int32 {
            return 42;
        }

        class PrivateClass {
            let field: Int32;
        }
    "#;

    let parser = plat_parser::Parser::new(source).unwrap();
    let program = parser.parse().unwrap();

    let temp_dir = TempDir::new().unwrap();

    // Should still generate docs (but will include private items too)
    let result = generate_docs(&program, temp_dir.path(), DocFormat::Markdown);
    assert!(result.is_ok());

    let readme_path = temp_dir.path().join("README.md");
    let content = fs::read_to_string(&readme_path).unwrap();
    assert!(content.contains("private_function"));
    assert!(content.contains("PrivateClass"));
}
