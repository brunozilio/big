#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

#[macro_use]
mod common;

use common::Fresh;
use store::ownership::ATTACHMENT;

scenarios!(using_and_giving_up_an_attachment_at_once_has_one_winner);

fn using_and_giving_up_an_attachment_at_once_has_one_winner(fresh: Fresh) {
    let place = fresh();
    let (one, two) = (place.open(0), place.open(0));
    for round in 0..40 {
        let id = format!("{round:04x}");
        one.attachment_uploaded(&id, "ana").expect("uploaded");
        let (used, gone) = std::thread::scope(|scope| {
            let using = scope.spawn(|| one.attachment_used(&id).expect("used"));
            let giving_up = scope.spawn(|| two.abandon_attachment(&id).expect("given up"));
            (using.join().expect("user"), giving_up.join().expect("cleaner"))
        });
        assert_ne!(used, gone, "round {round}: used {used}, given up {gone}");
        let owner = one.owner_of(ATTACHMENT, &id).expect("owner");
        assert_eq!(owner == "ana", used);
    }
}
