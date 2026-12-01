use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use tar::EntryType;

fn most_bytes() -> u64 {
    brand::content::PACKAGE_MOST_MB.number(1..=1_048_576, 1024) << 20
}

fn most_entries() -> usize {
    brand::content::PACKAGE_MOST_ENTRIES.count(1..=10_000_000, 50_000)
}

fn failed(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |error| format!("{}: {error}", path.display())
}

pub fn unpack(archive: &Path, into: &Path) -> Result<(), String> {
    unpack_at_most(archive, into, most_entries())
}

fn unpack_at_most(archive: &Path, into: &Path, most: usize) -> Result<(), String> {
    let opened = flate2::read::GzDecoder::new(BufReader::new(File::open(archive).map_err(failed(archive))?));
    let mut unpacked = tar::Archive::new(opened.take(most_bytes()));
    unpacked.set_preserve_permissions(false);
    for (at, entry) in unpacked.entries().map_err(failed(archive))?.enumerate() {
        if at >= most {
            return Err(format!("{} holds more than {most} entries", archive.display()));
        }
        let mut entry = entry.map_err(failed(archive))?;
        let named = entry.path().map(|path| path.display().to_string()).unwrap_or_default();
        match entry.header().entry_type() {
            EntryType::XGlobalHeader => continue,
            EntryType::Regular | EntryType::Directory | EntryType::Symlink => {}
            other => return Err(format!("{named} is a {other:?}, which a package cannot hold")),
        }
        if !entry.unpack_in(into).map_err(|error| format!("{named}: {error}"))? {
            return Err(format!("{named} leaves the package"));
        }
    }
    let root = into.canonicalize().map_err(failed(into))?;
    contained(&root, &root)
}

fn contained(root: &Path, dir: &Path) -> Result<(), String> {
    for entry in std::fs::read_dir(dir).map_err(failed(dir))? {
        let entry = entry.map_err(failed(dir))?;
        let kind = entry.file_type().map_err(failed(dir))?;
        let path = entry.path();
        if kind.is_symlink() && !path.canonicalize().is_ok_and(|found| found.starts_with(root)) {
            let told = path.strip_prefix(root).unwrap_or(&path);
            return Err(format!("{} is a link that leaves the package", told.display()));
        }
        if kind.is_dir() {
            contained(root, &path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(fill: impl FnOnce(&mut tar::Builder<flate2::write::GzEncoder<File>>)) -> tempfile::TempDir {
        let folder = tempfile::tempdir().expect("folder");
        let file = File::create(folder.path().join("a.tar.gz")).expect("file");
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(file, flate2::Compression::fast()));
        fill(&mut builder);
        builder.into_inner().expect("tar").finish().expect("gzip");
        folder
    }

    fn taken(folder: &tempfile::TempDir) -> Result<(), String> {
        let into = folder.path().join("into");
        std::fs::create_dir(&into).expect("into");
        unpack(&folder.path().join("a.tar.gz"), &into)
    }

    fn link(builder: &mut tar::Builder<flate2::write::GzEncoder<File>>, name: &str, target: &str, kind: EntryType) {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(kind);
        header.set_size(0);
        header.set_mode(0o644);
        builder.append_link(&mut header, name, target).expect("link");
    }

    #[test]
    fn a_package_of_too_many_entries_is_refused() {
        let many = written(|builder| {
            for at in 0..4 {
                let mut header = tar::Header::new_gnu();
                header.set_size(0);
                header.set_mode(0o644);
                builder.append_data(&mut header, format!("agents/{at}.ts"), b"".as_slice()).expect("file");
            }
        });
        let into = many.path().join("into");
        std::fs::create_dir(&into).expect("into");
        let archive = many.path().join("a.tar.gz");
        assert!(unpack_at_most(&archive, &into, 3).is_err_and(|why| why.contains("more than 3")));
        assert_eq!(unpack_at_most(&archive, &into, 4), Ok(()));
    }

    #[test]
    fn a_package_that_leaves_its_folder_or_is_cut_is_refused() {
        let outside = written(|builder| link(builder, "agents", "/etc", EntryType::Symlink));
        assert!(taken(&outside).is_err_and(|why| why.contains("leaves the package")));
        let hard = written(|builder| link(builder, "x", "/etc/hosts", EntryType::Link));
        assert!(taken(&hard).is_err_and(|why| why.contains("cannot hold")));
        let fine = written(|builder| {
            let mut header = tar::Header::new_gnu();
            header.set_size(3);
            header.set_mode(0o644);
            builder.append_data(&mut header, "agents/a.ts", b"abc".as_slice()).expect("file");
            link(builder, "agents/b.ts", "a.ts", EntryType::Symlink);
        });
        assert_eq!(taken(&fine), Ok(()));
        assert_eq!(std::fs::read(fine.path().join("into/agents/b.ts")).expect("read"), b"abc");
        let cut = written(|builder| {
            let mut header = tar::Header::new_gnu();
            header.set_size(300_000);
            header.set_mode(0o644);
            let noise: Vec<u8> = (0..300_000_u32).map(|at| (at.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
            builder.append_data(&mut header, "agents/a.ts", noise.as_slice()).expect("file");
        });
        let path = cut.path().join("a.tar.gz");
        let half = std::fs::read(&path).expect("read");
        std::fs::write(&path, &half[..half.len() / 2]).expect("cut");
        assert!(taken(&cut).is_err());
    }
}
