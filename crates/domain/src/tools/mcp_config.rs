pub const RESERVED_PREFIXES: [&str; 1] = [concat!(brand::command!(), "_")];

pub fn is_free_name(name: &str) -> bool {
    !RESERVED_PREFIXES.iter().any(|prefix| name.starts_with(prefix))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_platform_s_prefixes_are_not_free() {
        assert!(is_free_name("board"));
        assert!(!is_free_name(concat!(brand::command!(), "_memory")));
    }
}
