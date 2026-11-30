use std::path::{MAIN_SEPARATOR, Path};

pub fn home_relative(cwd: &Path, home: Option<&Path>) -> String {
    let home = home.filter(|home| !home.as_os_str().is_empty());
    match home.and_then(|home| cwd.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~{MAIN_SEPARATOR}{}", rest.display()),
        None => cwd.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_folders_inside_the_home_folder_are_shortened() {
        let home = Path::new("/Users/ana");
        assert_eq!(home_relative(Path::new("/Users/ana/code/app"), Some(home)), "~/code/app");
        assert_eq!(home_relative(home, Some(home)), "~");
        assert_eq!(home_relative(Path::new("/Users/ana2/x"), Some(home)), "/Users/ana2/x", "a sibling, not inside");
        assert_eq!(home_relative(Path::new("/srv/app"), Some(home)), "/srv/app");
        assert_eq!(home_relative(Path::new("/srv/app"), None), "/srv/app");
        assert_eq!(home_relative(Path::new("/srv/app"), Some(Path::new(""))), "/srv/app");
    }
}
