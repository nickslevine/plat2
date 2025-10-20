//! Extract documentation from AST into a structured format for generation.

use plat_ast::*;

/// Extracted documentation for an entire program/module
#[derive(Debug, Clone)]
pub struct ExtractedDocs {
    pub module_name: Option<String>,
    pub module_doc: Option<String>,
    pub functions: Vec<DocFunction>,
    pub type_aliases: Vec<DocTypeAlias>,
    pub newtypes: Vec<DocNewtype>,
    pub enums: Vec<DocEnum>,
    pub classes: Vec<DocClass>,
}

/// Documented function
#[derive(Debug, Clone)]
pub struct DocFunction {
    pub name: String,
    pub type_params: Vec<String>,
    pub params: Vec<DocParameter>,
    pub return_type: Option<Type>,
    pub is_public: bool,
    pub doc: Option<String>,
}

/// Documented parameter
#[derive(Debug, Clone)]
pub struct DocParameter {
    pub name: String,
    pub ty: Type,
    pub has_default: bool,
}

/// Documented type alias
#[derive(Debug, Clone)]
pub struct DocTypeAlias {
    pub name: String,
    pub ty: Type,
    pub is_public: bool,
    pub doc: Option<String>,
}

/// Documented newtype
#[derive(Debug, Clone)]
pub struct DocNewtype {
    pub name: String,
    pub underlying_type: Type,
    pub is_public: bool,
    pub doc: Option<String>,
}

/// Documented enum
#[derive(Debug, Clone)]
pub struct DocEnum {
    pub name: String,
    pub type_params: Vec<String>,
    pub variants: Vec<DocVariant>,
    pub methods: Vec<DocFunction>,
    pub is_public: bool,
    pub doc: Option<String>,
}

/// Documented enum variant
#[derive(Debug, Clone)]
pub struct DocVariant {
    pub name: String,
    pub fields: Vec<Type>,
    pub doc: Option<String>,
}

/// Documented class
#[derive(Debug, Clone)]
pub struct DocClass {
    pub name: String,
    pub type_params: Vec<String>,
    pub parent_class: Option<String>,
    pub fields: Vec<DocField>,
    pub methods: Vec<DocFunction>,
    pub is_public: bool,
    pub doc: Option<String>,
}

/// Documented field
#[derive(Debug, Clone)]
pub struct DocField {
    pub name: String,
    pub ty: Type,
    pub is_mutable: bool,
    pub is_public: bool,
    pub doc: Option<String>,
}

/// Utility type for doc items (used in various contexts)
#[derive(Debug, Clone)]
pub enum DocItem {
    Function(DocFunction),
    TypeAlias(DocTypeAlias),
    Newtype(DocNewtype),
    Enum(DocEnum),
    Class(DocClass),
}

pub struct DocExtractor<'a> {
    program: &'a Program,
}

impl<'a> DocExtractor<'a> {
    pub fn new(program: &'a Program) -> Self {
        Self { program }
    }

    pub fn extract(&self) -> crate::Result<ExtractedDocs> {
        let module_name = self.program.module_decl.as_ref().map(|m| m.path.join("::"));
        let module_doc = self.program.module_decl.as_ref().and_then(|m| m.module_doc.clone());

        let functions = self.extract_functions(&self.program.functions);
        let type_aliases = self.extract_type_aliases(&self.program.type_aliases);
        let newtypes = self.extract_newtypes(&self.program.newtypes);
        let enums = self.extract_enums(&self.program.enums);
        let classes = self.extract_classes(&self.program.classes);

        Ok(ExtractedDocs {
            module_name,
            module_doc,
            functions,
            type_aliases,
            newtypes,
            enums,
            classes,
        })
    }

    fn extract_functions(&self, functions: &[Function]) -> Vec<DocFunction> {
        functions
            .iter()
            .map(|f| DocFunction {
                name: f.name.clone(),
                type_params: f.type_params.clone(),
                params: f
                    .params
                    .iter()
                    .map(|p| DocParameter {
                        name: p.name.clone(),
                        ty: p.ty.clone(),
                        has_default: p.default_value.is_some(),
                    })
                    .collect(),
                return_type: f.return_type.clone(),
                is_public: f.is_public,
                doc: f.doc.clone(),
            })
            .collect()
    }

    fn extract_type_aliases(&self, type_aliases: &[TypeAlias]) -> Vec<DocTypeAlias> {
        type_aliases
            .iter()
            .map(|ta| DocTypeAlias {
                name: ta.name.clone(),
                ty: ta.ty.clone(),
                is_public: ta.is_public,
                doc: ta.doc.clone(),
            })
            .collect()
    }

    fn extract_newtypes(&self, newtypes: &[NewtypeDecl]) -> Vec<DocNewtype> {
        newtypes
            .iter()
            .map(|nt| DocNewtype {
                name: nt.name.clone(),
                underlying_type: nt.underlying_type.clone(),
                is_public: nt.is_public,
                doc: nt.doc.clone(),
            })
            .collect()
    }

    fn extract_enums(&self, enums: &[EnumDecl]) -> Vec<DocEnum> {
        enums
            .iter()
            .map(|e| DocEnum {
                name: e.name.clone(),
                type_params: e.type_params.clone(),
                variants: e
                    .variants
                    .iter()
                    .map(|v| DocVariant {
                        name: v.name.clone(),
                        fields: v.fields.clone(),
                        doc: v.doc.clone(),
                    })
                    .collect(),
                methods: self.extract_functions(&e.methods),
                is_public: e.is_public,
                doc: e.doc.clone(),
            })
            .collect()
    }

    fn extract_classes(&self, classes: &[ClassDecl]) -> Vec<DocClass> {
        classes
            .iter()
            .map(|c| DocClass {
                name: c.name.clone(),
                type_params: c.type_params.clone(),
                parent_class: c.parent_class.clone(),
                fields: c
                    .fields
                    .iter()
                    .map(|f| DocField {
                        name: f.name.clone(),
                        ty: f.ty.clone(),
                        is_mutable: f.is_mutable,
                        is_public: f.is_public,
                        doc: f.doc.clone(),
                    })
                    .collect(),
                methods: self.extract_functions(&c.methods),
                is_public: c.is_public,
                doc: c.doc.clone(),
            })
            .collect()
    }
}
