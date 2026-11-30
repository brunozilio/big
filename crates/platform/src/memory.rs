#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Pressure {
    Normal,
    Warning,
    Critical,
}

pub fn pressure() -> Pressure {
    crate::system::memory_pressure()
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn stalled(text: &str) -> Pressure {
    let share = |kind: &str| {
        let line = text.lines().find(|line| line.starts_with(kind))?;
        let value = line.split_whitespace().find_map(|part| part.strip_prefix("avg10="))?;
        value.parse::<f64>().ok()
    };
    if share("full").is_some_and(|share| share >= 5.0) {
        Pressure::Critical
    } else if share("some").is_some_and(|share| share >= 10.0) {
        Pressure::Warning
    } else {
        Pressure::Normal
    }
}

#[cfg(any(target_os = "macos", test))]
pub(crate) const fn levelled(level: i32) -> Pressure {
    match level {
        2 => Pressure::Warning,
        4 => Pressure::Critical,
        _ => Pressure::Normal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stalls_and_the_level_the_system_tells_become_a_pressure() {
        let told = |some: &str, full: &str| stalled(&format!("some avg10={some} avg60=0 avg300=0 total=1\nfull avg10={full} avg60=0 avg300=0 total=1\n"));
        assert_eq!(told("0.00", "0.00"), Pressure::Normal);
        assert_eq!(told("12.50", "0.10"), Pressure::Warning);
        assert_eq!(told("40.00", "9.00"), Pressure::Critical);
        assert_eq!(stalled("nothing"), Pressure::Normal);
        assert_eq!([1, 2, 4, 0, 9].map(levelled), [Pressure::Normal, Pressure::Warning, Pressure::Critical, Pressure::Normal, Pressure::Normal]);
        assert!(Pressure::Critical > Pressure::Warning);
        pressure();
    }
}
