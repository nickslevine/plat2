/// Validates that a name follows snake_case convention
pub fn is_snake_case(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }

    // Must start with lowercase letter or underscore
    let first_char = name.chars().next().unwrap();
    if !first_char.is_lowercase() && first_char != '_' {
        return false;
    }

    // Can only contain lowercase letters, digits, and underscores
    name.chars().all(|c| c.is_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Validates that a name follows TitleCase convention
pub fn is_title_case(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }

    // Must start with uppercase letter
    let first_char = name.chars().next().unwrap();
    if !first_char.is_uppercase() {
        return false;
    }

    // Can contain letters and digits, no underscores
    name.chars().all(|c| c.is_alphanumeric())
}

/// Convert a name to snake_case (simple heuristic)
pub fn to_snake_case(name: &str) -> String {
    let mut result = String::new();
    for (i, ch) in name.chars().enumerate() {
        if ch.is_uppercase() {
            if i > 0 {
                result.push('_');
            }
            result.push(ch.to_lowercase().next().unwrap());
        } else {
            result.push(ch);
        }
    }
    result
}
