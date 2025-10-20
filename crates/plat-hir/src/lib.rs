#[cfg(test)]
mod tests;

mod types;
pub use types::*;

mod naming;
pub use naming::*;

mod module_table;
pub use module_table::*;

mod substitution;
pub use substitution::*;

mod monomorphizer;
pub use monomorphizer::*;

mod type_checker;
pub use type_checker::*;

mod doc_validator;
pub use doc_validator::*;

mod lints;
pub use lints::*;
