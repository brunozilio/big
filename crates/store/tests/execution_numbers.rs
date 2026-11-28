#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

#[macro_use]
mod common;

use common::Fresh;

fn each_identity_keeps_one_number_and_no_two_share_it(fresh: Fresh) {
    let place = fresh();
    let store = place.open(0);
    let ana = store.execution_number("service:workflow:entrega").expect("workflow");
    let bia = store.execution_number("service:agent:dev").expect("agent");
    assert_ne!(ana, bia);
    assert_eq!(store.execution_number("service:workflow:entrega").expect("again"), ana);
    let reopened = place.open(0);
    assert_eq!(reopened.execution_number("service:agent:dev").expect("after reopening"), bia);
    assert!(ana >= 1 && bia >= 1);
}

scenarios!(each_identity_keeps_one_number_and_no_two_share_it);
