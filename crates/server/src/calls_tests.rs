use super::*;

#[test]
fn the_names_for_a_suggestion_are_trimmed_unique_and_few() {
    let given = json!([" acme/web ", "web", "", 3, "web", "a", "b", "c", "d", "e", "f", "g"]);
    assert_eq!(names_of(&given), ["acme/web", "web", "a", "b", "c", "d", "e", "f"]);
    assert!(names_of(&json!(null)).is_empty());
}
