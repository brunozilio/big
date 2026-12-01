use agent_engine::tools::kept::{BoardChange, Boards};
use domain::task_board::Board;

use super::Shared;
use super::documents::Documents;

pub(crate) const BOARDS: &str = "task boards";

pub(crate) struct DbBoards {
    documents: Documents,
}

impl DbBoards {
    pub(crate) fn on(shared: &Shared) -> Self {
        Self { documents: shared.documents() }
    }
}

impl Boards for DbBoards {
    fn change(&self, list: &str, change: &mut BoardChange<'_>) -> Result<(), String> {
        self.documents.update(BOARDS, list, &mut |board: &mut Board| change(board))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::db::testing::{Place, on_postgres};

    fn two_servers_add_to_one_board(place: &Place) {
        let boards: Vec<DbBoards> =
            (0..2).map(|_| DbBoards::on(&Shared::on(place.open(), Path::new("/srv")))).collect();
        std::thread::scope(|scope| {
            for (at, one) in boards.iter().enumerate() {
                scope.spawn(move || {
                    for turn in 0..5 {
                        let subject = format!("{at}-{turn}");
                        one.change("s", &mut |board| board.create(&subject, "", None).map(drop)).expect("added");
                    }
                });
            }
        });
        let mut listed = 0;
        boards[0]
            .change("s", &mut |board| {
                listed = board.listed().len();
                Ok(())
            })
            .expect("read");
        assert_eq!(listed, 10);
        let refused = boards[0].change("s", &mut |board| {
            board.create("half", "", None)?;
            Err("refused".to_owned())
        });
        assert_eq!(refused, Err("refused".to_owned()));
        boards[1]
            .change("s", &mut |board| {
                assert_eq!(board.listed().len(), 10, "a refused change is not kept");
                Ok(())
            })
            .expect("read");
    }

    #[test]
    fn one_board() {
        two_servers_add_to_one_board(&Place::file());
    }

    on_postgres!(one_board_on_postgres => two_servers_add_to_one_board);
}
