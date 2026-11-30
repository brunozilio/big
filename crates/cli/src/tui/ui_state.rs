use std::cell::RefCell;

use super::motion::Motion;
use super::rendered::Rendered;
use super::selection::Selection;

const PAGE: u16 = 10;

pub struct Ui {
    pub scroll: u16,
    pub expanded: bool,
    pub show_tasks: bool,
    pub bell: bool,
    pub redraw: bool,
    pub focused: bool,
    pub motion: RefCell<Motion>,
    pub rendered: RefCell<Rendered>,
    pub selection: Selection,
    pub quit: bool,
}

impl Default for Ui {
    fn default() -> Self {
        Self {
            scroll: 0,
            expanded: false,
            show_tasks: true,
            bell: false,
            redraw: false,
            focused: true,
            motion: RefCell::new(Motion::configured()),
            rendered: RefCell::default(),
            selection: Selection::default(),
            quit: false,
        }
    }
}

impl Ui {
    pub fn page_up(&mut self) {
        self.scroll = self.scroll.saturating_add(PAGE);
    }

    pub fn page_down(&mut self) {
        self.scroll = self.scroll.saturating_sub(PAGE);
    }
}
