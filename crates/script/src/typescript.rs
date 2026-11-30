use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use oxc::allocator::Allocator;
use oxc::ast::ast::{ImportDeclarationSpecifier, Statement, StringLiteral};
use oxc::codegen::Codegen;
use oxc::parser::Parser;
use oxc::semantic::SemanticBuilder;
use oxc::span::SourceType;
use oxc::str::JSStr;
use oxc::transformer::{JsxOptions, JsxRuntime, TransformOptions, Transformer};

const MOST_KEPT: usize = 512;

pub fn typed(id: &str) -> bool {
    id.ends_with(".ts") || id.ends_with(".mts")
}

pub fn compile(
    id: &str,
    text: &str,
    mut resolve: impl FnMut(&str) -> Result<String, String>,
) -> Result<(String, Vec<String>), String> {
    compile_named(id, text, |spec, _| resolve(spec))
}

pub fn compile_named(
    id: &str,
    text: &str,
    mut resolve: impl FnMut(&str, &[String]) -> Result<String, String>,
) -> Result<(String, Vec<String>), String> {
    let allocator = Allocator::default();
    let source_type = if typed(id) { SourceType::ts() } else { SourceType::mjs() };
    let parsed = Parser::new(&allocator, text, source_type).parse();
    if let Some(error) = parsed.diagnostics.iter().next() {
        return Err(format!("{id}: {error}"));
    }
    let mut program = parsed.program;
    let scoping = SemanticBuilder::new().build(&program).semantic.into_scoping();
    let transformed = Transformer::new(&allocator, Path::new(id), &TransformOptions::default())
        .build_with_scoping(scoping, &mut program);
    if let Some(error) = transformed.diagnostics.iter().next() {
        return Err(format!("{id}: {error}"));
    }
    let mut imports = Vec::new();
    for statement in program.body.iter_mut() {
        let names = names_of(statement);
        let Some(source) = source_of(statement) else { continue };
        let spec = source.value.as_str().unwrap_or_default().to_owned();
        let target = resolve(&spec, &names).map_err(|error| format!("{id}: {error}"))?;
        source.value = JSStr::from_str_in(&target, &&allocator);
        source.raw = None;
        imports.push(target);
    }
    Ok((Codegen::new().build(&program).code, imports))
}

pub const UI_FACTORY: &str = "React.createElement";

pub const UI_FRAGMENT: &str = "React.Fragment";

pub fn ui_module(id: &str, text: &str) -> Result<String, String> {
    let allocator = Allocator::default();
    let source_type = SourceType::from_path(id).map_err(|error| format!("{id}: {error}"))?;
    let parsed = Parser::new(&allocator, text, source_type).parse();
    if let Some(error) = parsed.diagnostics.iter().next() {
        return Err(format!("{id}: {error}"));
    }
    let mut program = parsed.program;
    let scoping = SemanticBuilder::new().build(&program).semantic.into_scoping();
    let jsx = JsxOptions {
        runtime: JsxRuntime::Classic,
        pragma: Some(UI_FACTORY.to_owned()),
        pragma_frag: Some(UI_FRAGMENT.to_owned()),
        ..JsxOptions::enable()
    };
    let options = TransformOptions { jsx, ..TransformOptions::default() };
    let transformed = Transformer::new(&allocator, Path::new(id), &options).build_with_scoping(scoping, &mut program);
    if let Some(error) = transformed.diagnostics.iter().next() {
        return Err(format!("{id}: {error}"));
    }
    if let Some(spec) = program.body.iter_mut().filter_map(source_of).map(|found| found.value.as_str().unwrap_or_default().to_owned()).find(|spec| sibling(id, spec).is_none()) {
        return Err(format!("{id}: a page module takes what it uses from the host it is given, and imports only its own files beside it ({spec})"));
    }
    Ok(Codegen::new().build(&program).code)
}

pub const UI_ENDINGS: [&str; 4] = [".tsx", ".ts", ".jsx", ".js"];

pub fn sibling(id: &str, spec: &str) -> Option<String> {
    if !(spec.starts_with("./") || spec.starts_with("../")) || !UI_ENDINGS.iter().any(|ending| spec.ends_with(ending)) {
        return None;
    }
    let mut parts: Vec<&str> = id.split('/').collect();
    let root = (*parts.first()?).to_owned();
    parts.pop();
    for part in spec.split('/') {
        match part {
            "." | "" => {}
            ".." => {
                parts.pop();
            }
            name => parts.push(name),
        }
    }
    (parts.len() > 1 && parts[0] == root).then(|| parts.join("/"))
}

fn names_of(statement: &Statement<'_>) -> Vec<String> {
    match statement {
        Statement::ImportDeclaration(declaration) => declaration
            .specifiers
            .iter()
            .flatten()
            .map(|specifier| match specifier {
                ImportDeclarationSpecifier::ImportSpecifier(named) => named.imported.name().to_string(),
                ImportDeclarationSpecifier::ImportDefaultSpecifier(_) => "default".to_owned(),
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(_) => "*".to_owned(),
            })
            .collect(),
        Statement::ExportFromDeclaration(declaration) => {
            declaration.specifiers.iter().map(|specifier| specifier.local.name().to_string()).collect()
        }
        Statement::ExportAllDeclaration(_) => vec!["*".to_owned()],
        _ => Vec::new(),
    }
}

fn source_of<'s, 'a>(statement: &'s mut Statement<'a>) -> Option<&'s mut StringLiteral<'a>> {
    match statement {
        Statement::ImportDeclaration(declaration) => Some(&mut declaration.source),
        Statement::ExportAllDeclaration(declaration) => Some(&mut declaration.source),
        Statement::ExportFromDeclaration(declaration) => Some(&mut declaration.source),
        _ => None,
    }
}

fn compiled() -> &'static Mutex<HashMap<u64, String>> {
    static CACHE: OnceLock<Mutex<HashMap<u64, String>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

pub fn plain(id: &str, text: &str) -> Result<String, String> {
    if !typed(id) {
        return Ok(text.to_owned());
    }
    let mut hasher = DefaultHasher::new();
    (id, text).hash(&mut hasher);
    let key = hasher.finish();
    if let Some(code) = compiled().lock().ok().and_then(|cache| cache.get(&key).cloned()) {
        return Ok(code);
    }
    let (code, _) = compile(id, text, |spec| Ok(spec.to_owned()))?;
    if let Ok(mut cache) = compiled().lock() {
        if cache.len() >= MOST_KEPT {
            cache.clear();
        }
        cache.insert(key, code.clone());
    }
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_module_becomes_plain_javascript_that_builds_elements_with_the_react_it_is_given() {
        let source = "import type { Host } from \"sdk/ui\";\nexport default function plugin(host: Host) {\n  const { React } = host;\n  const Hello = ({ name }: { name: string }) => <><b>{name}</b></>;\n  host.block(\"hello\", Hello);\n}\n";
        let code = ui_module("ui/hello.tsx", source).expect("compiled");
        assert!(code.contains("React.createElement"), "{code}");
        assert!(code.contains("React.Fragment"), "{code}");
        assert!(!code.contains("import") && !code.contains(": string"), "{code}");
        let importing = "import { x } from \"./parts/other.ts\";\nexport default () => x;\n";
        let kept = ui_module("ui/other.tsx", importing).expect("a file beside it");
        assert!(kept.contains("./parts/other.ts"), "{kept}");
        for spec in ["react", "../outside.ts", "./parts/other", "./../../up.ts"] {
            let text = format!("import {{ x }} from \"{spec}\";\nexport default () => x;\n");
            let refused = ui_module("ui/other.tsx", &text).err().unwrap_or_default();
            assert!(refused.contains(spec), "{refused}");
        }
        assert_eq!(sibling("ui/parts/a.tsx", "../b.ts").as_deref(), Some("ui/b.ts"));
        assert!(ui_module("ui/broken.tsx", "export default <").is_err());
    }

    #[test]
    fn a_typed_module_loses_its_types_and_keeps_its_imports() {
        let source = "import { a } from \"./a\";\nexport const spec: { name: string } = { name: \"x\" };\nexport default (n: number): number => n + a;";
        let (code, imports) = compile("tools/x.ts", source, |spec| Ok(format!("{spec}.ts"))).expect("compiled");
        assert_eq!(imports, ["./a.ts"]);
        assert!(code.contains("\"./a.ts\"") && !code.contains(": number"), "{code}");
        assert_eq!(plain("tools/x.js", "let a: number = 1;").expect("as is"), "let a: number = 1;");
        let plain_code = plain("tools/y.ts", "export const n: number = 1;").expect("plain");
        assert!(!plain_code.contains(": number"));
        assert_eq!(plain("tools/y.ts", "export const n: number = 1;").expect("cached"), plain_code);
        assert!(plain("tools/z.ts", "export const = ;").is_err());
    }

    #[test]
    fn each_import_reaches_the_resolver_with_the_names_it_takes() {
        let source = "import a, { b, c as d } from \"./x\";\nimport * as all from \"./y\";\nexport { e } from \"./z\";\nexport * from \"./w\";\nexport const f = [a, b, d, all];";
        let mut seen = Vec::new();
        compile_named("m.js", source, |spec, names| {
            seen.push((spec.to_owned(), names.to_vec()));
            Ok(spec.to_owned())
        })
        .expect("compiled");
        let names = |list: &[&str]| list.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>();
        assert_eq!(seen[0], ("./x".to_owned(), names(&["default", "b", "c"])));
        assert_eq!(seen[1], ("./y".to_owned(), names(&["*"])));
        assert_eq!(seen[2], ("./z".to_owned(), names(&["e"])));
        assert_eq!(seen[3], ("./w".to_owned(), names(&["*"])));
    }
}
