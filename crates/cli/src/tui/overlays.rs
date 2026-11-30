use super::picker::Picker;
use super::search::Search;

#[derive(Default)]
pub struct Overlays {
    pub picker: Option<Picker>,
    pub search: Option<Search>,
}

impl Overlays {
    pub fn any(&self) -> bool {
        self.picker.is_some() || self.search.is_some()
    }

    pub fn close(&mut self) {
        *self = Self::default();
    }
}
