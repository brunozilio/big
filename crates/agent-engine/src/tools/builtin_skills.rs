#[test]
fn every_shipped_skill_speaks_as_brand() {
    for (path, bytes) in content::builtin_files("skills/") {
        if path.ends_with("LICENSE.txt") || !path.ends_with(".md") {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        assert!(!brand::text(&text).contains("{{"), "{path}: an unknown placeholder");
    }
}
