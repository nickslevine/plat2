use plat_ast::Type;
use plat_lexer::Span;
use tower_lsp::lsp_types::{Position, Range};

/// Convert LSP position (line, character) to byte offset
pub fn position_to_offset(source: &str, position: Position) -> Option<usize> {
    let mut line = 0u32;
    let mut col = 0u32;
    let mut offset = 0;

    for ch in source.chars() {
        if line == position.line && col == position.character {
            return Some(offset);
        }
        if ch == '\n' {
            line += 1;
            col = 0;
        } else {
            col += 1;
        }
        offset += ch.len_utf8();
    }

    // Handle end of file
    if line == position.line && col == position.character {
        Some(offset)
    } else {
        None
    }
}

/// Convert byte offset to LSP position (line, character)
pub fn offset_to_position(source: &str, offset: usize) -> Position {
    let mut line = 0u32;
    let mut col = 0u32;
    let mut current = 0;

    for ch in source.chars() {
        if current >= offset {
            break;
        }
        if ch == '\n' {
            line += 1;
            col = 0;
        } else {
            col += 1;
        }
        current += ch.len_utf8();
    }

    Position { line, character: col }
}

/// Convert Span to LSP Range
pub fn span_to_range(source: &str, span: &Span) -> Range {
    Range {
        start: offset_to_position(source, span.start),
        end: offset_to_position(source, span.end),
    }
}

/// Simple type formatting for completion details and display
pub fn format_type_simple(ty: &Type) -> String {
    match ty {
        Type::Int8(_) => "Int8".to_string(),
        Type::Int16(_) => "Int16".to_string(),
        Type::Int32(_) => "Int32".to_string(),
        Type::Int64(_) => "Int64".to_string(),
        Type::Float8(_) => "Float8".to_string(),
        Type::Float16(_) => "Float16".to_string(),
        Type::Float32(_) => "Float32".to_string(),
        Type::Float64(_) => "Float64".to_string(),
        Type::Bool(_) => "Bool".to_string(),
        Type::String(_) => "String".to_string(),
        Type::List(elem_ty, _) => format!("List<{}>", format_type_simple(elem_ty)),
        Type::Dict(key_ty, val_ty, _) => {
            format!("Dict<{}, {}>", format_type_simple(key_ty), format_type_simple(val_ty))
        }
        Type::Set(elem_ty, _) => format!("Set<{}>", format_type_simple(elem_ty)),
        Type::Named(name, generics, _) => {
            if generics.is_empty() {
                name.clone()
            } else {
                let generic_strs: Vec<_> = generics.iter().map(|g| format_type_simple(g)).collect();
                format!("{}<{}>", name, generic_strs.join(", "))
            }
        }
    }
}
