//! Generate HTML documentation from extracted docs.

use crate::extractor::*;
use plat_ast::Type;
use std::fs;
use std::path::Path;

pub struct HtmlGenerator<'a> {
    docs: &'a ExtractedDocs,
}

impl<'a> HtmlGenerator<'a> {
    pub fn new(docs: &'a ExtractedDocs) -> Self {
        Self { docs }
    }

    pub fn generate(&self, output_dir: &Path) -> crate::Result<()> {
        fs::create_dir_all(output_dir)?;

        let output_file = output_dir.join("index.html");
        let mut content = String::new();

        // HTML header
        content.push_str("<!DOCTYPE html>\n");
        content.push_str("<html lang=\"en\">\n");
        content.push_str("<head>\n");
        content.push_str("    <meta charset=\"UTF-8\">\n");
        content.push_str("    <meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\">\n");

        if let Some(module_name) = &self.docs.module_name {
            content.push_str(&format!("    <title>{} - Plat Documentation</title>\n", module_name));
        } else {
            content.push_str("    <title>Plat Documentation</title>\n");
        }

        content.push_str(&self.get_css());
        content.push_str("</head>\n");
        content.push_str("<body>\n");

        // Main container
        content.push_str("    <div class=\"container\">\n");

        // Sidebar
        content.push_str("        <nav class=\"sidebar\">\n");
        content.push_str("            <h2>Contents</h2>\n");
        if !self.docs.type_aliases.is_empty() {
            content.push_str("            <h3>Type Aliases</h3>\n");
            content.push_str("            <ul>\n");
            for ta in &self.docs.type_aliases {
                content.push_str(&format!(
                    "                <li><a href=\"#type-{}\">{}</a></li>\n",
                    ta.name, ta.name
                ));
            }
            content.push_str("            </ul>\n");
        }
        if !self.docs.newtypes.is_empty() {
            content.push_str("            <h3>Newtypes</h3>\n");
            content.push_str("            <ul>\n");
            for nt in &self.docs.newtypes {
                content.push_str(&format!(
                    "                <li><a href=\"#newtype-{}\">{}</a></li>\n",
                    nt.name, nt.name
                ));
            }
            content.push_str("            </ul>\n");
        }
        if !self.docs.enums.is_empty() {
            content.push_str("            <h3>Enums</h3>\n");
            content.push_str("            <ul>\n");
            for e in &self.docs.enums {
                content.push_str(&format!(
                    "                <li><a href=\"#enum-{}\">{}</a></li>\n",
                    e.name, e.name
                ));
            }
            content.push_str("            </ul>\n");
        }
        if !self.docs.classes.is_empty() {
            content.push_str("            <h3>Classes</h3>\n");
            content.push_str("            <ul>\n");
            for c in &self.docs.classes {
                content.push_str(&format!(
                    "                <li><a href=\"#class-{}\">{}</a></li>\n",
                    c.name, c.name
                ));
            }
            content.push_str("            </ul>\n");
        }
        if !self.docs.functions.is_empty() {
            content.push_str("            <h3>Functions</h3>\n");
            content.push_str("            <ul>\n");
            for f in &self.docs.functions {
                content.push_str(&format!(
                    "                <li><a href=\"#fn-{}\">{}</a></li>\n",
                    f.name, f.name
                ));
            }
            content.push_str("            </ul>\n");
        }
        content.push_str("        </nav>\n");

        // Main content
        content.push_str("        <main class=\"content\">\n");

        // Module header
        if let Some(module_name) = &self.docs.module_name {
            content.push_str(&format!("            <h1>Module <code>{}</code></h1>\n", module_name));
        } else {
            content.push_str("            <h1>Documentation</h1>\n");
        }

        // Module documentation
        if let Some(module_doc) = &self.docs.module_doc {
            content.push_str("            <div class=\"module-doc\">\n");
            content.push_str(&format!("                <p>{}</p>\n", self.escape_html(module_doc)));
            content.push_str("            </div>\n");
        }

        // Type aliases
        if !self.docs.type_aliases.is_empty() {
            content.push_str("            <section id=\"type-aliases\">\n");
            content.push_str("                <h2>Type Aliases</h2>\n");
            for ta in &self.docs.type_aliases {
                self.generate_type_alias_html(&mut content, ta);
            }
            content.push_str("            </section>\n");
        }

        // Newtypes
        if !self.docs.newtypes.is_empty() {
            content.push_str("            <section id=\"newtypes\">\n");
            content.push_str("                <h2>Newtypes</h2>\n");
            for nt in &self.docs.newtypes {
                self.generate_newtype_html(&mut content, nt);
            }
            content.push_str("            </section>\n");
        }

        // Enums
        if !self.docs.enums.is_empty() {
            content.push_str("            <section id=\"enums\">\n");
            content.push_str("                <h2>Enums</h2>\n");
            for e in &self.docs.enums {
                self.generate_enum_html(&mut content, e);
            }
            content.push_str("            </section>\n");
        }

        // Classes
        if !self.docs.classes.is_empty() {
            content.push_str("            <section id=\"classes\">\n");
            content.push_str("                <h2>Classes</h2>\n");
            for c in &self.docs.classes {
                self.generate_class_html(&mut content, c);
            }
            content.push_str("            </section>\n");
        }

        // Functions
        if !self.docs.functions.is_empty() {
            content.push_str("            <section id=\"functions\">\n");
            content.push_str("                <h2>Functions</h2>\n");
            for f in &self.docs.functions {
                self.generate_function_html(&mut content, f);
            }
            content.push_str("            </section>\n");
        }

        content.push_str("        </main>\n");
        content.push_str("    </div>\n");
        content.push_str("</body>\n");
        content.push_str("</html>\n");

        fs::write(output_file, content)?;
        Ok(())
    }

    fn get_css(&self) -> &'static str {
        r#"    <style>
        * {
            margin: 0;
            padding: 0;
            box-sizing: border-box;
        }

        body {
            font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, Oxygen, Ubuntu, Cantarell, sans-serif;
            line-height: 1.6;
            color: #333;
            background: #f5f5f5;
        }

        .container {
            display: flex;
            max-width: 1400px;
            margin: 0 auto;
        }

        .sidebar {
            width: 250px;
            background: #2c3e50;
            color: #ecf0f1;
            padding: 20px;
            position: sticky;
            top: 0;
            height: 100vh;
            overflow-y: auto;
        }

        .sidebar h2 {
            font-size: 1.2em;
            margin-bottom: 15px;
            color: #3498db;
        }

        .sidebar h3 {
            font-size: 0.9em;
            margin-top: 15px;
            margin-bottom: 5px;
            color: #95a5a6;
            text-transform: uppercase;
        }

        .sidebar ul {
            list-style: none;
            margin-left: 10px;
        }

        .sidebar li {
            margin: 5px 0;
        }

        .sidebar a {
            color: #ecf0f1;
            text-decoration: none;
            font-size: 0.9em;
        }

        .sidebar a:hover {
            color: #3498db;
        }

        .content {
            flex: 1;
            padding: 40px;
            background: white;
            min-height: 100vh;
        }

        h1 {
            font-size: 2.5em;
            margin-bottom: 20px;
            color: #2c3e50;
            border-bottom: 3px solid #3498db;
            padding-bottom: 10px;
        }

        h2 {
            font-size: 2em;
            margin-top: 40px;
            margin-bottom: 20px;
            color: #34495e;
        }

        h3 {
            font-size: 1.5em;
            margin-top: 30px;
            margin-bottom: 15px;
            color: #34495e;
        }

        h4 {
            font-size: 1.2em;
            margin-top: 20px;
            margin-bottom: 10px;
            color: #555;
        }

        .item {
            margin-bottom: 40px;
            padding: 20px;
            background: #f9f9f9;
            border-left: 4px solid #3498db;
            border-radius: 4px;
        }

        .signature {
            background: #2c3e50;
            color: #ecf0f1;
            padding: 15px;
            border-radius: 5px;
            font-family: 'Consolas', 'Monaco', monospace;
            font-size: 0.95em;
            overflow-x: auto;
            margin-bottom: 15px;
        }

        .signature .keyword {
            color: #e74c3c;
        }

        .doc {
            margin-top: 15px;
            line-height: 1.8;
            color: #555;
        }

        .module-doc {
            background: #ecf0f1;
            padding: 20px;
            border-radius: 5px;
            margin-bottom: 30px;
        }

        code {
            background: #ecf0f1;
            padding: 2px 6px;
            border-radius: 3px;
            font-family: 'Consolas', 'Monaco', monospace;
            font-size: 0.9em;
        }

        .variants, .fields, .methods {
            margin-top: 20px;
        }

        .variants ul, .fields ul {
            list-style: none;
            margin-left: 20px;
        }

        .variants li, .fields li {
            margin: 8px 0;
            padding: 5px;
            background: white;
            border-radius: 3px;
        }

        .visibility {
            color: #e74c3c;
            font-weight: bold;
        }
    </style>
"#
    }

    fn generate_type_alias_html(&self, content: &mut String, ta: &DocTypeAlias) {
        let visibility = if ta.is_public { "pub " } else { "" };
        content.push_str(&format!("                <div class=\"item\" id=\"type-{}\">\n", ta.name));
        content.push_str(&format!("                    <h3><code>{}</code></h3>\n", ta.name));
        content.push_str(&format!(
            "                    <div class=\"signature\">{}type {} = {}</div>\n",
            visibility,
            ta.name,
            self.format_type(&ta.ty)
        ));
        if let Some(doc) = &ta.doc {
            content.push_str(&format!(
                "                    <div class=\"doc\">{}</div>\n",
                self.escape_html(doc)
            ));
        }
        content.push_str("                </div>\n");
    }

    fn generate_newtype_html(&self, content: &mut String, nt: &DocNewtype) {
        let visibility = if nt.is_public { "pub " } else { "" };
        content.push_str(&format!("                <div class=\"item\" id=\"newtype-{}\">\n", nt.name));
        content.push_str(&format!("                    <h3><code>{}</code></h3>\n", nt.name));
        content.push_str(&format!(
            "                    <div class=\"signature\">{}newtype {}({})</div>\n",
            visibility,
            nt.name,
            self.format_type(&nt.underlying_type)
        ));
        if let Some(doc) = &nt.doc {
            content.push_str(&format!(
                "                    <div class=\"doc\">{}</div>\n",
                self.escape_html(doc)
            ));
        }
        content.push_str("                </div>\n");
    }

    fn generate_enum_html(&self, content: &mut String, e: &DocEnum) {
        let visibility = if e.is_public { "pub " } else { "" };
        let type_params = if e.type_params.is_empty() {
            String::new()
        } else {
            format!("&lt;{}&gt;", e.type_params.join(", "))
        };

        content.push_str(&format!("                <div class=\"item\" id=\"enum-{}\">\n", e.name));
        content.push_str(&format!("                    <h3><code>{}{}</code></h3>\n", e.name, type_params));

        if let Some(doc) = &e.doc {
            content.push_str(&format!(
                "                    <div class=\"doc\">{}</div>\n",
                self.escape_html(doc)
            ));
        }

        content.push_str(&format!(
            "                    <div class=\"signature\">{}enum {}{} {{ ... }}</div>\n",
            visibility, e.name, type_params
        ));

        // Variants
        if !e.variants.is_empty() {
            content.push_str("                    <div class=\"variants\">\n");
            content.push_str("                        <h4>Variants</h4>\n");
            content.push_str("                        <ul>\n");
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
                content.push_str(&format!("                            <li><code>{}{}</code>", variant.name, fields));
                if let Some(doc) = &variant.doc {
                    content.push_str(&format!(" - {}", self.escape_html(doc)));
                }
                content.push_str("</li>\n");
            }
            content.push_str("                        </ul>\n");
            content.push_str("                    </div>\n");
        }

        // Methods
        if !e.methods.is_empty() {
            content.push_str("                    <div class=\"methods\">\n");
            content.push_str("                        <h4>Methods</h4>\n");
            for method in &e.methods {
                self.generate_function_html(content, method);
            }
            content.push_str("                    </div>\n");
        }

        content.push_str("                </div>\n");
    }

    fn generate_class_html(&self, content: &mut String, c: &DocClass) {
        let visibility = if c.is_public { "pub " } else { "" };
        let type_params = if c.type_params.is_empty() {
            String::new()
        } else {
            format!("&lt;{}&gt;", c.type_params.join(", "))
        };

        content.push_str(&format!("                <div class=\"item\" id=\"class-{}\">\n", c.name));
        content.push_str(&format!("                    <h3><code>{}{}</code></h3>\n", c.name, type_params));

        if let Some(doc) = &c.doc {
            content.push_str(&format!(
                "                    <div class=\"doc\">{}</div>\n",
                self.escape_html(doc)
            ));
        }

        let extends = if let Some(parent) = &c.parent_class {
            format!(" extends {}", parent)
        } else {
            String::new()
        };

        content.push_str(&format!(
            "                    <div class=\"signature\">{}class {}{}{} {{ ... }}</div>\n",
            visibility, c.name, type_params, extends
        ));

        // Fields
        if !c.fields.is_empty() {
            content.push_str("                    <div class=\"fields\">\n");
            content.push_str("                        <h4>Fields</h4>\n");
            content.push_str("                        <ul>\n");
            for field in &c.fields {
                let visibility = if field.is_public { "pub " } else { "" };
                let mutability = if field.is_mutable { "var" } else { "let" };
                content.push_str(&format!(
                    "                            <li><code>{}{} {}: {}</code>",
                    visibility,
                    mutability,
                    field.name,
                    self.format_type(&field.ty)
                ));
                if let Some(doc) = &field.doc {
                    content.push_str(&format!(" - {}", self.escape_html(doc)));
                }
                content.push_str("</li>\n");
            }
            content.push_str("                        </ul>\n");
            content.push_str("                    </div>\n");
        }

        // Methods
        if !c.methods.is_empty() {
            content.push_str("                    <div class=\"methods\">\n");
            content.push_str("                        <h4>Methods</h4>\n");
            for method in &c.methods {
                self.generate_function_html(content, method);
            }
            content.push_str("                    </div>\n");
        }

        content.push_str("                </div>\n");
    }

    fn generate_function_html(&self, content: &mut String, f: &DocFunction) {
        let visibility = if f.is_public { "pub " } else { "" };
        let type_params = if f.type_params.is_empty() {
            String::new()
        } else {
            format!("&lt;{}&gt;", f.type_params.join(", "))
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
            format!(" -&gt; {}", self.format_type(rt))
        } else {
            String::new()
        };

        content.push_str(&format!("                <div class=\"item\" id=\"fn-{}\">\n", f.name));
        content.push_str(&format!("                    <h4><code>{}</code></h4>\n", f.name));
        content.push_str(&format!(
            "                    <div class=\"signature\">{}fn {}{}({}){}</div>\n",
            visibility, f.name, type_params, params, return_type
        ));

        if let Some(doc) = &f.doc {
            content.push_str(&format!(
                "                    <div class=\"doc\">{}</div>\n",
                self.escape_html(doc)
            ));
        }

        content.push_str("                </div>\n");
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
                    self.escape_html(name)
                } else {
                    format!(
                        "{}&lt;{}&gt;",
                        self.escape_html(name),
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

    fn escape_html(&self, text: &str) -> String {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&#39;")
    }
}
