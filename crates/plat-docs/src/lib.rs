//! Documentation generation for the Plat language.
//!
//! This crate provides functionality to extract documentation from HIR
//! and generate HTML and Markdown documentation.

mod extractor;
mod markdown;
mod html;

pub use extractor::{DocExtractor, ExtractedDocs, DocItem};
pub use markdown::MarkdownGenerator;
pub use html::HtmlGenerator;

use std::path::Path;
use thiserror::Error;

#[derive(Error, Debug)]
pub enum DocError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Failed to extract documentation: {0}")]
    Extraction(String),

    #[error("Failed to generate documentation: {0}")]
    Generation(String),
}

pub type Result<T> = std::result::Result<T, DocError>;

/// Generate documentation for a program.
pub fn generate_docs(
    program: &plat_ast::Program,
    output_dir: &Path,
    format: DocFormat,
) -> Result<()> {
    // Extract documentation from AST
    let extractor = DocExtractor::new(program);
    let docs = extractor.extract()?;

    // Generate output based on format
    match format {
        DocFormat::Markdown => {
            let generator = MarkdownGenerator::new(&docs);
            generator.generate(output_dir)?;
        }
        DocFormat::Html => {
            let generator = HtmlGenerator::new(&docs);
            generator.generate(output_dir)?;
        }
    }

    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocFormat {
    Markdown,
    Html,
}
