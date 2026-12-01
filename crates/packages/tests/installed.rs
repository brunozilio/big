#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

use std::path::Path;

use objects::testing::Place;
use objects::{Key, Objects, Put};
use packages::{Kept, Package, Packages};

struct Server {
    data: tempfile::TempDir,
    objects: Objects,
    packages: Packages,
}

fn server(place: &Place) -> Server {
    let data = tempfile::tempdir().expect("data");
    let objects = Objects::remote(data.path(), place.remote("app"));
    let packages = Packages::new(Kept::on(objects.clone()), data.path());
    Server { data, objects, packages }
}

impl Server {
    fn kept(&self) -> Kept {
        Kept::on(self.objects.clone())
    }

    fn text(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.data.path().join("links").join(name).join("agents/a.ts")).ok()
    }

    fn publish(&self, name: &str, text: &str) -> Package {
        let sha256 = self.kept().upload(&packed(self.data.path(), text)).expect("uploaded");
        let package = Package { name: name.into(), sha256, commit: text.into(), ..Package::default() };
        self.kept().change(&mut |now| Ok(Some(now.with(package.clone())))).expect("listed");
        package
    }

    fn archive(&self, package: &Package) -> Key {
        Key::new(format!("packages/archives/{}.tar.gz", package.sha256)).expect("key")
    }
}

fn packed(folder: &Path, text: &str) -> std::path::PathBuf {
    let path = folder.join("packed.tar.gz");
    let file = std::fs::File::create(&path).expect("archive");
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(file, flate2::Compression::fast()));
    let mut header = tar::Header::new_gnu();
    header.set_size(text.len() as u64);
    header.set_mode(0o644);
    builder.append_data(&mut header, "agents/a.ts", text.as_bytes()).expect("file");
    builder.into_inner().expect("tar").finish().expect("gzip");
    path
}

#[test]
fn what_one_server_installs_updates_and_removes_appears_on_the_other_and_on_an_empty_disk() {
    let place = Place::start();
    let (one, two) = (server(&place), server(&place));
    assert_eq!(two.packages.sync().expect("nothing yet").version, 0);
    one.publish("flow", "v1");
    assert_eq!(one.packages.sync().expect("one").changed, ["flow"]);
    assert_eq!(two.packages.sync().expect("two").changed, ["flow"]);
    assert_eq!((one.text("flow"), two.text("flow")), (Some("v1".into()), Some("v1".into())));
    assert!(two.packages.sync().expect("again").changed.is_empty());

    two.publish("flow", "v2");
    two.publish("other", "x");
    let synced = one.packages.sync().expect("updated");
    assert_eq!((synced.version, one.text("flow")), (3, Some("v2".into())));
    assert_eq!(two.packages.sync().expect("two").print, synced.print);

    one.kept().change(&mut |now| Ok(Some(now.without("other")))).expect("removed");
    assert_eq!(two.packages.sync().expect("gone").changed, ["other"]);
    assert!(!two.data.path().join("links/other").exists() && !two.data.path().join("sdks/other").exists());

    let fresh = server(&place);
    assert_eq!(fresh.packages.sync().expect("empty disk").changed, ["flow"]);
    assert_eq!(fresh.text("flow"), Some("v2".into()));

    let back = two.kept().back(Some(1)).expect("back");
    assert_eq!((back.version, back.packages.len()), (5, 1));
    one.packages.sync().expect("one");
    assert_eq!(one.text("flow"), Some("v1".into()));
}

#[test]
fn a_package_that_does_not_verify_is_never_loaded_and_the_former_one_stays() {
    let place = Place::start();
    let (one, two) = (server(&place), server(&place));
    one.publish("flow", "v1");
    two.packages.sync().expect("first");
    let bad = one.publish("flow", "v2");
    let other = one.publish("other", "fine");
    let forged = std::fs::read(packed(one.data.path(), "forged")).expect("bytes");
    one.objects.now().put(&one.archive(&bad), forged, Put::of("application/gzip")).expect("forged");
    let refused = two.packages.sync().expect_err("refused");
    assert!(refused.contains("flow") && refused.contains("does not match its digest"), "{refused}");
    assert_eq!((two.text("flow"), two.text("other")), (Some("v1".into()), None), "nothing of that list is taken");
    let empty = server(&place);
    assert!(empty.packages.sync().is_err());
    assert_eq!(empty.text("flow"), None);

    one.objects.now().delete(&one.archive(&bad)).expect("gone");
    assert!(two.packages.sync().is_err_and(|why| why.contains("not in the storage")));
    one.kept().back(Some(1)).expect("back");
    two.packages.sync().expect("again");
    assert_eq!((two.text("flow"), two.text("other")), (Some("v1".into()), None));
    let left: Vec<_> = std::fs::read_dir(two.data.path().join("sdks/flow")).expect("versions").flatten().collect();
    assert_eq!(left.len(), 1, "no staging folder is left: {left:?}");
    assert!(!two.data.path().join("sdks").join(&other.name).join(&other.sha256).join("x").exists());
}

#[test]
fn a_list_that_cannot_be_read_leaves_what_is_installed() {
    let place = Place::start();
    let (one, two) = (server(&place), server(&place));
    one.publish("flow", "v1");
    two.packages.sync().expect("first");
    let key = Key::new("packages/manifests/000000000002.json").expect("key");
    one.objects.now().put(&key, b"{\"version\":2,\"packages\":[],".to_vec(), Put::of("x/y")).expect("cut");
    assert!(two.packages.sync().is_err());
    assert_eq!(two.text("flow"), Some("v1".into()));
}

#[test]
fn installs_from_several_servers_at_once_are_all_kept() {
    let place = Place::start();
    let servers: Vec<Server> = (0..4).map(|_| server(&place)).collect();
    std::thread::scope(|scope| {
        for (at, server) in servers.iter().enumerate() {
            scope.spawn(move || server.publish(&format!("p{at}"), &format!("text {at}")));
        }
    });
    for server in &servers {
        assert_eq!(server.packages.sync().expect("synced").version, 4);
        assert!((0..4).all(|at| server.text(&format!("p{at}")) == Some(format!("text {at}"))));
    }
}

#[test]
fn a_folder_the_deployment_placed_becomes_the_listed_version_and_what_it_does_not_list_stays() {
    let place = Place::start();
    let one = server(&place);
    for (name, text) in [("flow", "placed"), ("storage", "bootstrap")] {
        let folder = one.data.path().join("links").join(name).join("agents");
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(folder.join("a.ts"), text).expect("text");
    }
    one.publish("flow", "listed");
    one.packages.sync().expect("synced");
    assert_eq!((one.text("flow"), one.text("storage")), (Some("listed".into()), Some("bootstrap".into())));
    let hidden = std::fs::read_dir(one.data.path().join("links")).expect("links").flatten();
    assert_eq!(hidden.filter(|entry| entry.file_name().to_string_lossy().starts_with('.')).count(), 0);
}

#[test]
fn two_processes_over_one_disk_install_without_touching_each_other() {
    let place = Place::start();
    let one = server(&place);
    one.publish("flow", "v1");
    let sync = || Packages::new(one.kept(), one.data.path()).sync().expect("synced");
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(sync);
        }
    });
    assert_eq!(one.text("flow"), Some("v1".into()));
}
