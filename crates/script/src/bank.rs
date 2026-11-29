use oxc::allocator::Allocator;
use oxc::ast::ast::{
    Declaration, ExportDefaultDeclaration, ExportDefaultDeclarationKind, ImportDeclaration, ImportDeclarationSpecifier,
    Statement,
};
use oxc::parser::Parser;
use oxc::span::{GetSpan, SourceType};

struct Rewrite {
    start: usize,
    end: usize,
    with: String,
}

#[derive(Default)]
struct Shape {
    rewrites: Vec<Rewrite>,
    getters: Vec<(String, String)>,
    stars: Vec<String>,
}

fn quoted(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_default()
}

fn spec(literal: &oxc::ast::ast::StringLiteral<'_>) -> String {
    literal.value.as_str().unwrap_or_default().to_owned()
}

fn from(id: &str) -> String {
    format!("__m[{}]", quoted(id))
}

fn declared(declaration: &Declaration<'_>) -> Vec<String> {
    match declaration {
        Declaration::FunctionDeclaration(function) => function.id.iter().map(|id| id.name.to_string()).collect(),
        Declaration::ClassDeclaration(class) => class.id.iter().map(|id| id.name.to_string()).collect(),
        Declaration::VariableDeclaration(variables) => variables
            .declarations
            .iter()
            .filter_map(|variable| variable.id.get_binding_identifier().map(|id| id.name.to_string()))
            .collect(),
        _ => Vec::new(),
    }
}

fn imported(import: &ImportDeclaration<'_>) -> String {
    let module = from(&spec(&import.source));
    let bindings = import.specifiers.iter().flatten().map(|specifier| match specifier {
        ImportDeclarationSpecifier::ImportSpecifier(named) => {
            format!("const {} = {module}[{}];\n", named.local.name, quoted(&named.imported.name()))
        }
        ImportDeclarationSpecifier::ImportDefaultSpecifier(default) => {
            format!("const {} = {module}.default;\n", default.local.name)
        }
        ImportDeclarationSpecifier::ImportNamespaceSpecifier(all) => format!("const {} = {module};\n", all.local.name),
    });
    bindings.collect()
}

fn defaulted(code: &str, export: &ExportDefaultDeclaration<'_>, shape: &mut Shape) {
    let start = export.span.start as usize;
    let inner = export.declaration.span();
    let named = match &export.declaration {
        ExportDefaultDeclarationKind::FunctionDeclaration(function) => function.id.as_ref().map(|id| id.name.to_string()),
        ExportDefaultDeclarationKind::ClassDeclaration(class) => class.id.as_ref().map(|id| id.name.to_string()),
        _ => None,
    };
    match named {
        Some(name) => {
            shape.rewrites.push(Rewrite { start, end: inner.start as usize, with: String::new() });
            shape.getters.push(("default".to_owned(), name));
        }
        None => {
            let body = code.get(inner.start as usize..inner.end as usize).unwrap_or_default();
            let with = format!("const __default = {body};\n");
            shape.rewrites.push(Rewrite { start, end: export.span.end as usize, with });
            shape.getters.push(("default".to_owned(), "__default".to_owned()));
        }
    }
}

fn shaped(id: &str, code: &str) -> Result<Shape, String> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, code, SourceType::mjs()).parse();
    if let Some(error) = parsed.diagnostics.first() {
        return Err(format!("{id}: {error}"));
    }
    let mut shape = Shape::default();
    for statement in &parsed.program.body {
        let span = statement.span();
        let whole = |with: String| Rewrite { start: span.start as usize, end: span.end as usize, with };
        match statement {
            Statement::ImportDeclaration(import) => shape.rewrites.push(whole(imported(import))),
            Statement::ExportDeclaration(export) => {
                let end = export.declaration.span().start as usize;
                shape.rewrites.push(Rewrite { start: span.start as usize, end, with: String::new() });
                shape.getters.extend(declared(&export.declaration).into_iter().map(|name| (name.clone(), name)));
            }
            Statement::ExportNamedDeclaration(export) => {
                shape.rewrites.push(whole(String::new()));
                let named = export.specifiers.iter();
                shape.getters.extend(named.map(|one| (one.exported.name().to_string(), one.local.name().to_string())));
            }
            Statement::ExportFromDeclaration(export) => {
                shape.rewrites.push(whole(String::new()));
                let module = from(&spec(&export.source));
                for one in &export.specifiers {
                    let read = format!("{module}[{}]", quoted(&one.local.name()));
                    shape.getters.push((one.exported.name().to_string(), read));
                }
            }
            Statement::ExportAllDeclaration(all) => {
                shape.rewrites.push(whole(String::new()));
                match &all.exported {
                    Some(name) => shape.getters.push((name.name().to_string(), from(&spec(&all.source)))),
                    None => shape.stars.push(spec(&all.source)),
                }
            }
            Statement::ExportDefaultDeclaration(export) => defaulted(code, export, &mut shape),
            _ => {}
        }
    }
    Ok(shape)
}

fn wrapped(id: &str, code: &str, shape: &Shape) -> String {
    let mut body = code.to_owned();
    for rewrite in shape.rewrites.iter().rev() {
        if body.is_char_boundary(rewrite.start) && body.is_char_boundary(rewrite.end) {
            body.replace_range(rewrite.start..rewrite.end, &rewrite.with);
        }
    }
    let getters: Vec<String> = shape
        .getters
        .iter()
        .map(|(name, read)| format!("{}: {{ get: () => {read}, enumerable: true }}", quoted(name)))
        .collect();
    let stars: String = shape
        .stars
        .iter()
        .map(|star| {
            let module = from(star);
            format!("for (const key of Object.keys({module})) if (key !== \"default\" && !(key in __e)) Object.defineProperty(__e, key, {{ get: () => {module}[key], enumerable: true }});\n")
        })
        .collect();
    format!(
        "(() => {{\n\"use strict\";\nconst __e = {};\nObject.defineProperties(__e, {{ {} }});\n{stars}{body}\n}})();\n",
        from(id),
        getters.join(", ")
    )
}

pub fn bundled(modules: &[(String, String)], root: &str, entry: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut exported = Vec::new();
    for (id, code) in modules {
        let shape = shaped(id, code)?;
        if id == root {
            exported = shape.getters.iter().map(|(name, _)| name.clone()).collect();
        }
        out.push_str(&wrapped(id, code, &shape));
    }
    if !exported.iter().any(|name| name == entry) {
        return Err(format!("{root}: a script of the bank exports an async function {entry}(input)"));
    }
    let ids: Vec<String> = modules.iter().map(|(id, _)| format!("{}: {{}}", quoted(id))).collect();
    Ok(format!("(() => {{\nconst __m = {{ {} }};\n{out}return {};\n}})()", ids.join(", "), from(root)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modules(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(id, code)| ((*id).to_owned(), (*code).to_owned())).collect()
    }

    #[test]
    fn a_graph_becomes_one_expression_that_gives_the_exports_of_its_root() {
        let graph = modules(&[
            ("lib/a.js", "export const a = 1;\nexport default function twice(n) { return n * 2; }\n"),
            ("lib/b.js", "export * from \"lib/a.js\";\nexport { default as twice } from \"lib/a.js\";\nconst b = 2;\nexport { b as bee };\nexport default 3;\n"),
            (
                "scripts/x.js",
                "import twice, { a } from \"lib/a.js\";\nimport * as all from \"lib/b.js\";\nimport three from \"lib/b.js\";\nexport const spec = { name: \"x\" };\nexport async function run(input) { return twice(a) + all.bee + all.a + all.twice(three) + input; }\n",
            ),
        ]);
        let code = bundled(&graph, "scripts/x.js", "run").expect("bundled");
        assert!(code.starts_with("(() => {") && code.ends_with("})()"), "{code}");
        assert!(!code.contains("import ") && !code.contains("export "), "{code}");
        let source = format!("export default async function () {{ const m = {code}; return [m.spec.name, await m.run(10)]; }}");
        let ran = crate::run_modules(
            &[("x.js".to_owned(), source)],
            "x.js",
            "default",
            &[],
            std::sync::Arc::new(Nothing),
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            crate::Limit::Busy(std::time::Duration::from_secs(5)),
        )
        .expect("ran");
        assert_eq!(ran, serde_json::json!(["x", 2 + 2 + 1 + 6 + 10]));
    }

    struct Nothing;

    impl crate::Host for Nothing {
        fn call(&self, function: &str, _: serde_json::Value) -> Result<serde_json::Value, String> {
            Err(format!("{function} is not here"))
        }
    }

    #[test]
    fn a_root_that_lacks_run_or_does_not_parse_is_refused() {
        assert!(bundled(&modules(&[("scripts/b.js", "export const spec = {};")]), "scripts/b.js", "run").is_err());
        assert!(bundled(&modules(&[("scripts/d.js", "export const = ;")]), "scripts/d.js", "run").is_err());
        assert!(bundled(&modules(&[("scripts/e.js", "export async function main() {}")]), "scripts/e.js", "main").is_ok());
        assert!(bundled(&modules(&[("scripts/e.js", "export async function main() {}")]), "scripts/e.js", "run").is_err());
    }
}
