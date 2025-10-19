// Code actions module - re-exports all code action finders

pub mod accessors;
pub mod extract_variable;
pub mod field_init;
pub mod imports;
pub mod inline;
pub mod let_var;
pub mod match_arms;
pub mod return_stmt;
pub mod string_concat;
pub mod test_generation;
pub mod type_cast;
pub mod unreachable;
pub mod virtual_methods;
pub mod visibility;

// Re-export main types for convenient access
pub use accessors::{GeneratableAccessor, GetterSetterFinder};
pub use extract_variable::{ExtractableExpression, ExpressionExtractor};
pub use field_init::{MissingFieldInit, MissingFieldInitFinder};
pub use imports::{ImportDecl, OrganizeImportsFinder, UnusedImport, UnusedImportsFinder};
pub use inline::{InlineVariableFinder, InlineableVariable};
pub use let_var::LetVarFinder;
pub use match_arms::{IncompleteMatch, MissingArm, MissingMatchArmsFinder};
pub use return_stmt::{MissingReturn, MissingReturnFinder};
pub use string_concat::{StringConcatFinder, StringConcatenation};
pub use test_generation::{TestGeneratorFinder, TestableFunction};
pub use type_cast::{TypeMismatch, TypeMismatchFinder};
pub use unreachable::UnreachableCodeFinder;
pub use virtual_methods::{MissingVirtualMethod, MissingVirtualMethodsFinder};
pub use visibility::PrivateSymbolFinder;
