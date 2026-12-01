#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerKind {
    Model,
    Mode,
    Effort,
    Agent,
    Conversation,
}

#[derive(Debug)]
pub struct Picker {
    pub kind: PickerKind,
    pub title: String,
    pub items: Vec<(String, String)>,
    pub query: String,
    pub cursor: usize,
}

impl Picker {
    pub fn new(kind: PickerKind, title: &str, items: Vec<(String, String)>, cursor: usize) -> Self {
        Self { kind, title: title.to_owned(), items, query: String::new(), cursor }
    }

    pub fn found(&self) -> Vec<usize> {
        let words: Vec<String> = self.query.split_whitespace().map(str::to_lowercase).collect();
        let matches = |(name, about): &(String, String)| {
            let shown = format!("{name} {about}").to_lowercase();
            words.iter().all(|word| shown.contains(word))
        };
        self.items.iter().enumerate().filter(|(_, item)| matches(item)).map(|(at, _)| at).collect()
    }

    pub fn picked(&self) -> Option<usize> {
        self.found().get(self.cursor).copied()
    }

    pub fn narrow(&mut self, text: &str) {
        self.query.extend(text.chars().filter(|c| !c.is_control()));
        self.cursor = 0;
    }

    pub fn widen(&mut self) {
        self.query.pop();
        self.cursor = 0;
    }

    pub fn up(&mut self) {
        self.cursor = super::commands::step(self.cursor, self.found().len(), false);
    }

    pub fn down(&mut self) {
        self.cursor = super::commands::step(self.cursor, self.found().len(), true);
    }

    pub fn window(&self) -> std::ops::Range<usize> {
        super::commands::shown(self.found().len(), self.cursor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picker(len: usize, cursor: usize) -> Picker {
        let items = (0..len).map(|i| (format!("m{i}"), String::new())).collect();
        Picker::new(PickerKind::Model, "Model", items, cursor)
    }

    #[test]
    fn a_long_list_shows_a_window_that_follows_the_cursor() {
        assert_eq!(picker(30, 0).window(), 0..super::super::commands::SHOWN);
        assert_eq!(picker(30, 20).window(), 13..21);
        assert_eq!(picker(30, 29).window(), 22..30);
        assert_eq!(picker(3, 2).window(), 0..3);
    }

    #[test]
    fn wrapping_up_from_the_top_shows_the_last_items() {
        let mut picker = picker(30, 0);
        picker.up();
        assert_eq!(picker.window(), 22..30);
    }

    #[test]
    fn typing_keeps_the_items_that_have_every_word_in_the_name_or_beside_it() {
        let items = [("Big One", "local:one"), ("Small", "local:two"), ("Big Two", "far:two")];
        let items = items.map(|(name, about)| (name.to_owned(), about.to_owned())).to_vec();
        let mut picker = Picker::new(PickerKind::Model, "Model", items, 2);
        picker.narrow("TWO b");
        assert_eq!((picker.found(), picker.picked()), (vec![2], Some(2)));
        picker.narrow("zz");
        assert_eq!((picker.found(), picker.picked()), (Vec::new(), None), "nothing to pick");
        picker.up();
        for _ in 0..4 {
            picker.widen();
        }
        assert_eq!(picker.found(), [1, 2]);
        picker.down();
        assert_eq!(picker.picked(), Some(2));
    }
}
