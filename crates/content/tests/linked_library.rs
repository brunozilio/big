#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

use content::{Edit, Origin, change, editable, origin};

const HELLO: &str = "skills/hello/SKILL.md";

#[test]
fn what_an_installed_package_brings_is_read_edited_and_restored() {
    let (home, package) = (tempfile::tempdir().expect("home"), tempfile::tempdir().expect("package"));
    let file = package.path().join(HELLO);
    std::fs::create_dir_all(file.parent().expect("parent")).expect("folder");
    std::fs::write(&file, "---\nname: hello\n---\nHello from {{NAME}}").expect("written");
    content::use_folder(home.path().to_path_buf()).expect("folder");
    content::use_links(vec![package.path().canonicalize().expect("package")]).expect("links");
    let shipped = format!("---\nname: hello\n---\nHello from {}", brand::NAME);

    assert_eq!((origin(HELLO), editable(HELLO)), (Origin::Shipped, Some(shipped.clone())));
    change(&[Edit::of(HELLO, Some("mine"))], "").expect("edited");
    assert_eq!((origin(HELLO), editable(HELLO)), (Origin::Edited, Some("mine".into())));
    change(&[Edit::of(HELLO, None)], "").expect("restored");
    assert_eq!((origin(HELLO), editable(HELLO)), (Origin::Shipped, Some(shipped)));
    assert!(!home.path().join(HELLO).exists(), "the package is read again");
    assert!(file.exists(), "the package itself is never changed");
}
