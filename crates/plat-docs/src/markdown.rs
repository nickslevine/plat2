//! Generate Markdown documentation from extracted docs.

use crate::extractor::*;
use plat_ast::Type;
use std::fs;
use std::path::Path;

pub struct MarkdownGenerator<'a> {
    docs: &'a ExtractedDocs,
}

impl<'a> MarkdownGenerator<'a> {
    pub fn new(docs: &'a ExtractedDocs) -> Self {
        Self { docs }
    }

    pub fn generate(&self, output_dir: &Path) -> crate::Result<()> {
        fs::create_dir_all(output_dir)?;

        let output_file = output_dir.join("README.md");
        let mut content = String::new();

        // Module header
        if let Some(module_name) = &self.docs.module_name {
            content.push_str(&format!("# Module `{}`\n\n", module_name));
        } else {
            content.push_str("# Documentation\n\n");
        }

        // Module documentation
        if let Some(module_doc) = &self.docs.module_doc {
            content.push_str(module_doc);
            content.push_str("\n\n");
        }

        // Table of contents
        content.push_str("## Contents\n\n");
        if !self.docs.type_aliases.is_empty() {
            content.push_str("- [Type Aliases](#type-aliases)\n");
        }
        if !self.docs.newtypes.is_empty() {
            content.push_str("- [Newtypes](#newtypes)\n");
        }
        if !self.docs.enums.is_empty() {
            content.push_str("- [Enums](#enums)\n");
        }
        if !self.docs.classes.is_empty() {
            content.push_str("- [Classes](#classes)\n");
        }
        if !self.docs.functions.is_empty() {
            content.push_str("- [Functions](#functions)\n");
        }
        content.push_str("\n---\n\n");

        // Type aliases
        if !self.docs.type_aliases.is_empty() {
            content.push_str("## Type Aliases\n\n");
            for ta in &self.docs.type_aliases {
                self.generate_type_alias(&mut content, ta);
            }
            content.push_str("\n");
        }

        // Newtypes
        if !self.docs.newtypes.is_empty() {
            content.push_str("## Newtypes\n\n");
            for nt in &self.docs.newtypes {
                self.generate_newtype(&mut content, nt);
            }
            content.push_str("\n");
        }

        // Enums
        if !self.docs.enums.is_empty() {
            content.push_str("## Enums\n\n");
            for e in &self.docs.enums {
                self.generate_enum(&mut content, e);
            }
            content.push_str("\n");
        }

        // Classes
        if !self.docs.classes.is_empty() {
            content.push_str("## Classes\n\n");
            for c in &self.docs.classes {
                self.generate_class(&mut content, c);
            }
            content.push_str("\n");
        }

        // Functions
        if !self.docs.functions.is_empty() {
            content.push_str("## Functions\n\n");
            for f in &self.docs.functions {
                self.generate_function(&mut content, f);
            }
        }

        fs::write(output_file, content)?;
        Ok(())
    }

    fn generate_type_alias(&self, content: &mut String, ta: &DocTypeAlias) {
        let visibility = if ta.is_public { "pub " } else { "" };
        content.push_str(&format!("### `{}`\n\n", ta.name));
        content.push_str(&format!(
            "```plat\n{}type {} = {}\n```\n\n",
            visibility,
            ta.name,
            self.format_type(&ta.ty)
        ));
        if let Some(doc) = &ta.doc {
            content.push_str(doc);
            content.push_str("\n\n");
        }
        content.push_str("---\n\n");
    }

    fn generate_newtype(&self, content: &mut String, nt: &DocNewtype) {
        let visibility = if nt.is_public { "pub " } else { "" };
        content.push_str(&format!("### `{}`\n\n", nt.name));
        content.push_str(&format!(
            "```plat\n{}newtype {}({})\n```\n\n",
            visibility,
            nt.name,
            self.format_type(&nt.underlying_type)
        ));
        if let Some(doc) = &nt.doc {
            content.push_str(doc);
            content.push_str("\n\n");
        }
        content.push_str("---\n\n");
    }

    fn generate_enum(&self, content: &mut String, e: &DocEnum) {
        let visibility = if e.is_public { "pub " } else { "" };
        let type_params = if e.type_params.is_empty() {
            String::new()
        } else {
            format!("<{}>", e.type_params.join(", "))
        };

        content.push_str(&format!("### `{}{}`\n\n", e.name, type_params));

        if let Some(doc) = &e.doc {
            content.push_str(doc);
            content.push_str("\n\n");
        }

        content.push_str(&format!(
            "```plat\n{}enum {}{} {{\n",
            visibility, e.name, type_params
        ));

        for variant in &e.variants {
            let fields = if variant.fields.is_empty() {
                String::new()
            } else {
                format!(
                    "({})",
                    variant
                        .fields
                        .iter()
                        .map(|f| self.format_type(f))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            content.push_str(&format!("    {}{},\n", variant.name, fields));
        }

        content.push_str("}\n```\n\n");

        // Variant documentation
        if e.variants.iter().any(|v| v.doc.is_some()) {
            content.push_str("#### Variants\n\n");
            for variant in &e.variants {
                if let Some(doc) = &variant.doc {
                    content.push_str(&format!("- **`{}`**: ", variant.name));
                    content.push_str(doc);
                    content.push_str("\n");
                }
            }
            content.push_str("\n");
        }

        // Methods
        if !e.methods.is_empty() {
            content.push_str("#### Methods\n\n");
            for method in &e.methods {
                self.generate_function(content, method);
            }
        }

        content.push_str("---\n\n");
    }

    fn generate_class(&self, content: &mut String, c: &DocClass) {
        let visibility = if c.is_public { "pub " } else { "" };
        let type_params = if c.type_params.is_empty() {
            String::new()
        } else {
            format!("<{}>", c.type_params.join(", "))
        };

        content.push_str(&format!("### `{}{}`\n\n", c.name, type_params));

        if let Some(doc) = &c.doc {
            content.push_str(doc);
            content.push_str("\n\n");
        }

        // Class signature
        content.push_str(&format!("```plat\n{}class {}{}", visibility, c.name, type_params));
        if let Some(parent) = &c.parent_class {
            content.push_str(&format!(" extends {}", parent));
        }
        content.push_str(" { ... }\n```\n\n");

        // Fields
        if !c.fields.is_empty() {
            content.push_str("#### Fields\n\n");
            for field in &c.fields {
                let visibility = if field.is_public { "pub " } else { "" };
                let mutability = if field.is_mutable { "var" } else { "let" };
                content.push_str(&format!(
                    "- **`{}{} {}: {}`**",
                    visibility,
                    mutability,
                    field.name,
                    self.format_type(&field.ty)
                ));
                if let Some(doc) = &field.doc {
                    content.push_str(": ");
                    content.push_str(doc);
                }
                content.push_str("\n");
            }
            content.push_str("\n");
        }

        // Methods
        if !c.methods.is_empty() {
            content.push_str("#### Methods\n\n");
            for method in &c.methods {
                self.generate_function(content, method);
            }
        }

        content.push_str("---\n\n");
    }

    fn generate_function(&self, content: &mut String, f: &DocFunction) {
        let visibility = if f.is_public { "pub " } else { "" };
        let type_params = if f.type_params.is_empty() {
            String::new()
        } else {
            format!("<{}>", f.type_params.join(", "))
        };

        let params = f
            .params
            .iter()
            .map(|p| {
                let default = if p.has_default { " = ..." } else { "" };
                format!("{}: {}{}", p.name, self.format_type(&p.ty), default)
            })
            .collect::<Vec<_>>()
            .join(", ");

        let return_type = if let Some(rt) = &f.return_type {
            format!(" -> {}", self.format_type(rt))
        } else {
            String::new()
        };

        content.push_str(&format!("#### `{}`\n\n", f.name));
        content.push_str(&format!(
            "```plat\n{}fn {}{}({}){}\n```\n\n",
            visibility, f.name, type_params, params, return_type
        ));

        if let Some(doc) = &f.doc {
            content.push_str(doc);
            content.push_str("\n\n");
        }
    }

    fn format_type(&self, ty: &Type) -> String {
        match ty {
            Type::Bool(_) => "Bool".to_string(),
            Type::Int8(_) => "Int8".to_string(),
            Type::Int16(_) => "Int16".to_string(),
            Type::Int32(_) => "Int32".to_string(),
            Type::Int64(_) => "Int64".to_string(),
            Type::Float8(_) => "Float8".to_string(),
            Type::Float16(_) => "Float16".to_string(),
            Type::Float32(_) => "Float32".to_string(),
            Type::Float64(_) => "Float64".to_string(),
            Type::String(_) => "String".to_string(),
            Type::List(inner, _) => format!("List[{}]", self.format_type(inner)),
            Type::Dict(k, v, _) => format!("Dict[{}, {}]", self.format_type(k), self.format_type(v)),
            Type::Set(inner, _) => format!("Set[{}]", self.format_type(inner)),
            Type::Named(name, type_args, _) => {
                if type_args.is_empty() {
                    name.clone()
                } else {
                    format!(
                        "{}<{}>",
                        name,
                        type_args
                            .iter()
                            .map(|t| self.format_type(t))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                }
            }
        }
    }
}
