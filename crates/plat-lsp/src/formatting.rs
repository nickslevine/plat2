use plat_fmt::Formatter;
use tower_lsp::lsp_types::*;

/// Format a document and return the text edits to apply
pub fn format_document(content: &str) -> Option<Vec<TextEdit>> {
    match Formatter::format(content) {
        Ok(formatted) => {
            // Create a text edit that replaces the entire document
            let num_lines = content.lines().count() as u32;
            let last_line = content.lines().last().unwrap_or("");
            let last_char = last_line.chars().count() as u32;

            Some(vec![TextEdit {
                range: Range {
                    start: Position {
                        line: 0,
                        character: 0,
                    },
                    end: Position {
                        line: num_lines.saturating_sub(1),
                        character: last_char,
                    },
                },
                new_text: formatted,
            }])
        }
        Err(_) => {
            // If formatting fails (e.g., syntax errors), return None
            None
        }
    }
}
