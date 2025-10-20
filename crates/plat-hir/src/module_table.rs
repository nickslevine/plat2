use crate::{ClassInfo, EnumInfo, FunctionSignature};
use std::collections::HashMap;

/// Module-aware symbol table for tracking declarations across modules
#[derive(Debug, Clone)]
pub struct ModuleSymbolTable {
    /// Current module path (e.g., "database::connection")
    pub current_module: String,
    /// Imported modules (from `use` statements)
    pub imports: Vec<String>,
    /// Map of qualified names to their types (e.g., "database::connect" -> function signature)
    pub global_symbols: HashMap<String, Symbol>,
}

#[derive(Debug, Clone)]
pub enum Symbol {
    Function(FunctionSignature),
    Enum(EnumInfo),
    Class(ClassInfo),
}

impl ModuleSymbolTable {
    pub fn new(module_path: String) -> Self {
        Self {
            current_module: module_path,
            imports: Vec::new(),
            global_symbols: HashMap::new(),
        }
    }

    /// Add an import statement
    pub fn add_import(&mut self, module_path: String) {
        self.imports.push(module_path);
    }

    /// Register a symbol in the current module
    pub fn register(&mut self, name: &str, symbol: Symbol) {
        let qualified_name = if self.current_module.is_empty() {
            name.to_string()
        } else {
            format!("{}::{}", self.current_module, name)
        };
        eprintln!("DEBUG register: Registering '{}' (module: '{}', name: '{}')",
                  qualified_name, self.current_module, name);
        self.global_symbols.insert(qualified_name, symbol);
    }

    /// Resolve a name to a qualified name using imports
    pub fn resolve(&self, name: &str) -> Option<String> {
        eprintln!("DEBUG resolve: called with name='{}', current_module='{}', imports={:?}",
                  name, self.current_module, self.imports);

        // Handle partially qualified names (e.g., "json::stringify")
        if name.contains("::") {
            let parts: Vec<&str> = name.splitn(2, "::").collect();
            if parts.len() == 2 {
                let (module_prefix, symbol_name) = (parts[0], parts[1]);
                eprintln!("DEBUG resolve: split '{}' → module_prefix='{}', symbol_name='{}'",
                          name, module_prefix, symbol_name);

                // Check if module_prefix matches any import
                for import in &self.imports {
                    eprintln!("DEBUG resolve: checking import '{}'", import);
                    // Match if import ends with "::module_prefix" or equals "module_prefix"
                    if import.ends_with(&format!("::{}", module_prefix)) || import == module_prefix {
                        let fully_qualified = format!("{}::{}", import, symbol_name);
                        eprintln!("DEBUG resolve: checking global_symbols for '{}'", fully_qualified);
                        if self.global_symbols.contains_key(&fully_qualified) {
                            eprintln!("DEBUG resolve: FOUND! '{}' → '{}'", name, fully_qualified);
                            return Some(fully_qualified);
                        } else {
                            eprintln!("DEBUG resolve: NOT in global_symbols");
                        }
                    }
                }
            }

            // If no import matched, try as-is (might be already fully qualified)
            eprintln!("DEBUG resolve: '{}' contains :: but no matching import, returning as-is", name);
            return Some(name.to_string());
        }

        // Check in current module first
        let current_qualified = if self.current_module.is_empty() {
            name.to_string()
        } else {
            format!("{}::{}", self.current_module, name)
        };

        if self.global_symbols.contains_key(&current_qualified) {
            return Some(current_qualified);
        }

        // Check in imported modules
        for import in &self.imports {
            let qualified = format!("{}::{}", import, name);
            if self.global_symbols.contains_key(&qualified) {
                return Some(qualified);
            }
        }

        // Check global scope (no module prefix)
        if self.global_symbols.contains_key(name) {
            return Some(name.to_string());
        }

        None
    }
}
