use crate::shell::{SimpleCommand, simple_commands as split_command};

fn normalized(part: &str) -> String {
    let bare = SimpleCommand::bare(part);
    let mut words = bare.split_whitespace().skip_while(|word| assigns(word));
    let program = words.next().map(|program| program.rsplit('/').next().unwrap_or(program));
    program.into_iter().chain(words).collect::<Vec<_>>().join(" ")
}

fn assigns(word: &str) -> bool {
    word.split_once('=')
        .is_some_and(|(name, _)| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
}

pub(super) type Wrappers = Vec<Vec<String>>;

pub(super) fn peeled_program(command: &str, wrappers: &Wrappers) -> String {
    let (parts, _) = split_command(command);
    let first = parts.first().and_then(|part| peeled(&normalized(part), wrappers).into_iter().next());
    first.unwrap_or_else(|| "shell".to_owned())
}

pub(super) fn invocations(command: &str, wrappers: &Wrappers) -> Option<Vec<Vec<String>>> {
    if piped(command) {
        return None;
    }
    let (parts, _) = split_command(command);
    Some(parts.into_iter().map(|part| peeled(&normalized(part), wrappers)).filter(|words| !words.is_empty()).collect())
}

fn peeled(normalized: &str, wrappers: &Wrappers) -> Vec<String> {
    let words: Vec<String> = normalized.split(' ').filter(|word| !word.is_empty()).map(str::to_owned).collect();
    let wrapper = wrappers.iter().find(|wrapper| !wrapper.is_empty() && words.starts_with(wrapper));
    match wrapper {
        Some(wrapper) => words[wrapper.len()..].iter().skip_while(|word| word.starts_with('-')).cloned().collect(),
        None => words,
    }
}

fn piped(command: &str) -> bool {
    let bytes = command.as_bytes();
    let (mut single, mut double, mut i) = (false, false, 0);
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if !single => i += 1,
            b'\'' if !double => single = !single,
            b'"' if !single => double = !double,
            b'|' if !single && !double => {
                if bytes.get(i + 1) == Some(&b'|') {
                    i += 1;
                } else if i == 0 || bytes[i - 1] != b'>' {
                    return true;
                }
            }
            _ => {}
        }
        i += 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrappers() -> Wrappers {
        ["via", "run through"].iter().map(|text| text.split(' ').map(str::to_owned).collect()).collect()
    }

    fn words(command: &str) -> Vec<Vec<String>> {
        invocations(command, &wrappers()).unwrap_or_default()
    }

    #[test]
    fn each_part_of_a_command_names_its_program_without_wrappers() {
        assert_eq!(words("cd crates && LOG=1 maker all -p x"), [vec!["cd", "crates"], vec!["maker", "all", "-p", "x"]]);
        assert_eq!(words("via --yes prover src"), [vec!["prover", "src"]]);
        assert_eq!(words("run through prover || echo 'a | b'"), [vec!["prover"], vec!["echo", "'a", "|", "b'"]]);
        assert_eq!(words("run prover"), [vec!["run", "prover"]], "the whole wrapper has to lead");
        assert_eq!(words("/usr/bin/git status"), [vec!["git", "status"]]);
    }

    #[test]
    fn a_piped_command_already_chose_its_output() {
        assert!(invocations("maker -v ./... | grep -- '--- ok'", &wrappers()).is_none());
        assert!(invocations("maker |& tail", &wrappers()).is_none());
        assert!(invocations("echo 'a|b' >| out.txt", &wrappers()).is_some());
    }

    #[test]
    fn the_program_names_the_command_for_the_savings() {
        assert_eq!(peeled_program("FOO=1 maker all | tail -5", &wrappers()), "maker");
        assert_eq!(peeled_program("via prover run", &wrappers()), "prover");
        assert_eq!(peeled_program("   ", &wrappers()), "shell");
    }
}
