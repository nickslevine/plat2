use plat_ast::Expression;
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum HirType {
    Bool,
    Int8,
    Int16,
    Int32,
    Int64,
    Float8,
    Float16,
    Float32,
    Float64,
    String,
    List(Box<HirType>),
    Dict(Box<HirType>, Box<HirType>), // key type, value type
    Set(Box<HirType>), // element type
    Enum(String, Vec<HirType>), // name, type parameters
    Class(String, Vec<HirType>), // name, type parameters
    TypeParameter(String), // For generic type parameters like T, U, etc.
    Newtype(String), // Distinct type wrapping another type
    Task(Box<HirType>), // Task<T> for concurrent spawn expressions
    Channel(Box<HirType>), // Channel<T> for message passing between tasks
    Unit, // For functions that don't return anything
    Never, // For functions that never return (panic, process_exit)
}

#[derive(Debug, Clone)]
pub struct FunctionSignature {
    pub type_params: Vec<String>, // Generic type parameters
    pub params: Vec<(String, HirType)>, // (param_name, param_type)
    pub default_values: Vec<Option<Expression>>, // default values for parameters
    pub return_type: HirType,
    pub is_mutable: bool,
    pub is_public: bool, // true if function/method is public
    pub doc: Option<String>, // Documentation comment
}

#[derive(Debug, Clone)]
pub struct EnumInfo {
    pub name: String,
    pub type_params: Vec<String>,
    pub variants: HashMap<String, Vec<HirType>>, // variant name -> field types
    pub variant_docs: HashMap<String, Option<String>>, // variant name -> documentation
    pub methods: HashMap<String, FunctionSignature>,
    pub is_public: bool, // true if enum is public
    pub doc: Option<String>, // Documentation comment
}

#[derive(Debug, Clone)]
pub struct VariantInfo {
    pub enum_name: String,
    pub variant_name: String,
    pub field_types: Vec<HirType>,
}

#[derive(Debug, Clone)]
pub struct ClassInfo {
    pub name: String,
    pub type_params: Vec<String>,
    pub parent_class: Option<String>, // None for no inheritance
    pub parent_class_type_args: Vec<HirType>, // Type arguments for parent class (e.g., Int32 in Iterator<Int32>)
    pub fields: HashMap<String, FieldInfo>, // field name -> field info
    pub methods: HashMap<String, FunctionSignature>,
    pub virtual_methods: HashMap<String, FunctionSignature>, // methods that can be overridden
    pub static_methods: HashMap<String, FunctionSignature>, // static methods (no self parameter)
    pub is_public: bool, // true if class is public
    pub doc: Option<String>, // Documentation comment
}

#[derive(Debug, Clone)]
pub struct FieldInfo {
    pub ty: HirType,
    pub is_mutable: bool,
    pub is_public: bool, // true if field is public
    pub doc: Option<String>, // Documentation comment
}
