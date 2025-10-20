pub use plat_lexer::IntType;
use plat_lexer::Span;
use serde::{Serialize, Deserialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Program {
    pub module_decl: Option<ModuleDecl>,
    pub use_decls: Vec<UseDecl>,
    pub type_aliases: Vec<TypeAlias>,
    pub newtypes: Vec<NewtypeDecl>,
    pub test_blocks: Vec<TestBlock>,
    pub bench_blocks: Vec<BenchBlock>,
    pub functions: Vec<Function>,
    pub enums: Vec<EnumDecl>,
    pub classes: Vec<ClassDecl>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModuleDecl {
    pub path: Vec<String>, // e.g., ["database", "connection"] for "mod database::connection;"
    pub module_doc: Option<String>, // Module-level documentation from //!
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UseDecl {
    pub path: Vec<String>, // e.g., ["database"] for "use database;"
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TypeAlias {
    pub name: String,
    pub ty: Type,
    pub is_public: bool,
    pub doc: Option<String>, // Documentation from ///
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewtypeDecl {
    pub name: String,
    pub underlying_type: Type,
    pub is_public: bool,
    pub doc: Option<String>, // Documentation from ///
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TestBlock {
    pub name: String, // Test block description
    pub functions: Vec<Function>, // All functions within the test block
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchBlock {
    pub name: String, // Benchmark block description
    pub functions: Vec<Function>, // All functions within the benchmark block
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Function {
    pub name: String,
    pub type_params: Vec<String>, // Generic type parameters, e.g., <T, U>
    pub params: Vec<Parameter>,
    pub return_type: Option<Type>,
    pub body: Block,
    pub is_mutable: bool,
    pub is_virtual: bool,    // true if method is virtual (can be overridden)
    pub is_override: bool,   // true if method overrides a parent method
    pub is_public: bool,     // true if function/method is public (has pub keyword)
    pub is_static: bool,     // true if method is static (no self parameter)
    pub doc: Option<String>, // Documentation from ///
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Parameter {
    pub name: String,
    pub name_span: Span, // Span of just the parameter name
    pub ty: Type,
    pub default_value: Option<Expression>,
    pub span: Span, // Span of the entire parameter declaration
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Type {
    Bool(Span),
    Int8(Span),
    Int16(Span),
    Int32(Span),
    Int64(Span),
    Float8(Span),
    Float16(Span),
    Float32(Span),
    Float64(Span),
    String(Span),
    List(Box<Type>, Span),
    Dict(Box<Type>, Box<Type>, Span), // Key type, Value type, span
    Set(Box<Type>, Span), // Element type, span
    Named(String, Vec<Type>, Span), // e.g., Option<T>, Message
}

impl Type {
    /// Get the span of this type
    pub fn span(&self) -> Span {
        match self {
            Type::Bool(span) => *span,
            Type::Int8(span) => *span,
            Type::Int16(span) => *span,
            Type::Int32(span) => *span,
            Type::Int64(span) => *span,
            Type::Float8(span) => *span,
            Type::Float16(span) => *span,
            Type::Float32(span) => *span,
            Type::Float64(span) => *span,
            Type::String(span) => *span,
            Type::List(_, span) => *span,
            Type::Dict(_, _, span) => *span,
            Type::Set(_, span) => *span,
            Type::Named(_, _, span) => *span,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub statements: Vec<Statement>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Statement {
    Let {
        name: String,
        ty: Type,
        value: Expression,
        span: Span,
    },
    Var {
        name: String,
        ty: Type,
        value: Expression,
        span: Span,
    },
    Expression(Expression),
    Return {
        value: Option<Expression>,
        span: Span,
    },
    If {
        condition: Expression,
        then_branch: Block,
        else_branch: Option<Block>,
        span: Span,
    },
    While {
        condition: Expression,
        body: Block,
        span: Span,
    },
    For {
        variable: String,
        variable_type: Type,
        iterable: Expression,
        body: Block,
        span: Span,
    },
    Print {
        value: Expression,
        span: Span,
    },
    Concurrent {
        body: Block,
        span: Span,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Expression {
    Literal(Literal),
    Identifier {
        name: String,
        span: Span,
    },
    Binary {
        left: Box<Expression>,
        op: BinaryOp,
        op_span: Span, // Span of just the operator token
        right: Box<Expression>,
        span: Span, // Span of the entire binary expression
    },
    Unary {
        op: UnaryOp,
        op_span: Span, // Span of just the operator token
        operand: Box<Expression>,
        span: Span, // Span of the entire unary expression
    },
    Call {
        function: String,
        args: Vec<NamedArg>,
        type_args: Option<Vec<Type>>, // Type arguments for generic calls (populated during HIR type checking)
        span: Span,
    },
    Assignment {
        target: Box<Expression>, // Can be Identifier or MemberAccess
        value: Box<Expression>,
        span: Span,
    },
    Index {
        object: Box<Expression>,
        index: Box<Expression>,
        span: Span,
    },
    MethodCall {
        object: Box<Expression>,
        method: String,
        args: Vec<NamedArg>,
        type_args: Option<Vec<Type>>, // Type arguments for generic method calls (populated during HIR type checking)
        span: Span,
    },
    Block(Block),
    EnumConstructor {
        enum_name: String,
        variant: String,
        args: Vec<NamedArg>,
        span: Span,
    },
    Match {
        value: Box<Expression>,
        arms: Vec<MatchArm>,
        span: Span,
    },
    Try {
        expression: Box<Expression>,
        span: Span,
    },
    Self_ {
        span: Span,
    },
    MemberAccess {
        object: Box<Expression>,
        member: String,
        span: Span,
    },
    ConstructorCall {
        class_name: String,
        args: Vec<NamedArg>,
        span: Span,
    },
    SuperCall {
        method: String,
        args: Vec<NamedArg>,
        span: Span,
    },
    Range {
        start: Box<Expression>,
        end: Box<Expression>,
        inclusive: bool, // true for ..=, false for ..
        span: Span,
    },
    If {
        condition: Box<Expression>,
        then_branch: Box<Expression>,
        else_branch: Option<Box<Expression>>,
        span: Span,
    },
    Cast {
        value: Box<Expression>,
        target_type: Type,
        span: Span,
    },
    Spawn {
        body: Box<Expression>,
        span: Span,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Literal {
    Bool(bool, Span),
    Integer(i64, IntType, Span), // value, type (i32/i64), span
    Float(f64, FloatType, Span), // value, type (f32/f64), span
    String(String, Span),
    InterpolatedString(Vec<InterpolationPart>, Span),
    Array(Vec<Expression>, Span),
    Dict(Vec<(Expression, Expression)>, Span), // Key-value pairs
    Set(Vec<Expression>, Span), // Set elements
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum FloatType {
    F8,
    F16,
    F32,
    F64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum InterpolationPart {
    Text(String),
    Expression(Box<Expression>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum BinaryOp {
    Add,
    Subtract,
    Multiply,
    Divide,
    Modulo,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    And,
    Or,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum UnaryOp {
    Not,
    Negate,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnumDecl {
    pub name: String,
    pub type_params: Vec<String>,
    pub variants: Vec<EnumVariant>,
    pub methods: Vec<Function>,
    pub is_public: bool,
    pub doc: Option<String>, // Documentation from ///
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnumVariant {
    pub name: String,
    pub fields: Vec<Type>,
    pub doc: Option<String>, // Documentation from ///
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub body: Expression,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Pattern {
    EnumVariant {
        enum_name: Option<String>,
        variant: String,
        bindings: Vec<(String, Type)>,
        span: Span,
    },
    Identifier {
        name: String,
        span: Span,
    },
    Literal(Literal),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClassDecl {
    pub name: String,
    pub type_params: Vec<String>,
    pub parent_class: Option<String>, // None for no inheritance, Some(name) for inheritance
    pub parent_class_type_args: Vec<Type>, // Type arguments for parent class (e.g., <Int32> in Iterator<Int32>)
    pub fields: Vec<FieldDecl>,
    pub methods: Vec<Function>,
    pub is_public: bool,
    pub doc: Option<String>, // Documentation from ///
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldDecl {
    pub name: String,
    pub ty: Type,
    pub is_mutable: bool, // true for var, false for let
    pub is_public: bool,  // true if field is public (has pub keyword)
    pub doc: Option<String>, // Documentation from ///
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NamedArg {
    pub name: String,
    pub value: Expression,
    pub span: Span,
}