mod support;

use axum::http::{Method, StatusCode};
use serde_json::json;
use support::{World, fixture};

#[tokio::test(flavor = "multi_thread")]
async fn the_page_modules_of_a_linked_folder_are_listed_and_served_as_javascript() {
    let linked = tempfile::tempdir().expect("folder");
    let root = linked.path().join("flow");
    std::fs::create_dir_all(root.join("ui")).expect("dir");
    let module = "export default function plugin(host: { React: any; block: (type: string, view: unknown) => void }) {\n  const { React } = host;\n  host.block(\"tally\", () => <b>1</b>);\n}\n";
    std::fs::write(root.join("ui/tally.tsx"), module).expect("write");
    std::fs::write(root.join("ui/broken.tsx"), "import x from \"react\";\nexport default x;\n").expect("write");
    std::fs::create_dir_all(root.join("ui/parts")).expect("dir");
    std::fs::write(root.join("ui/parts/count.ts"), "export const count = (n: number): number => n + 1;\n").expect("write");
    std::fs::write(root.join("ui/whole.tsx"), "import { count } from \"./parts/count.ts\";\nexport default function plugin(host: any) { host.block(\"whole\", () => count(1)); }\n").expect("write");
    assert!(content::use_links(vec![root]).is_ok(), "one set of links per test process");
    let world = World::with(&[], Vec::new()).await;
    let listed = world.get("/api/ui/modules").await;
    fixture("ui_modules", &listed);
    assert_eq!(
        listed,
        json!([
            { "id": "flow/ui/broken.tsx", "url": "/api/ui/modules/flow/ui/broken.tsx" },
            { "id": "flow/ui/tally.tsx", "url": "/api/ui/modules/flow/ui/tally.tsx" },
            { "id": "flow/ui/whole.tsx", "url": "/api/ui/modules/flow/ui/whole.tsx" },
        ])
    );
    let (status, code) = world.send(Method::GET, "/api/ui/modules/flow/ui/tally.tsx", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(code.as_str().is_some_and(|code| code.contains("React.createElement") && !code.contains(": any")), "{code}");
    let (status, code) = world.send(Method::GET, "/api/ui/modules/flow/ui/whole.tsx", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(code.as_str().is_some_and(|code| code.contains("./parts/count.ts")), "{code}");
    let (status, code) = world.send(Method::GET, "/api/ui/modules/flow/ui/parts/count.ts", None).await;
    assert_eq!(status, StatusCode::OK, "a file a module imports is served beside it");
    assert!(code.as_str().is_some_and(|code| code.contains("n + 1") && !code.contains(": number")), "{code}");
    let (status, _) = world.send(Method::GET, "/api/ui/modules/flow/ui/broken.tsx", None).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "a module that imports a package is refused");
    let (status, _) = world.send(Method::GET, "/api/ui/modules/flow/ui/missing.tsx", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = world.send(Method::GET, "/api/ui/modules/other/ui/tally.tsx", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
