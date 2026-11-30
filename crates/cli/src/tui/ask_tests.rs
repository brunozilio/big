use app::AskId;

use super::*;

fn permission_ask(rememberable: bool, scopes: &[Scope], ttl: Option<u64>) -> Pending {
    let consent = Offer { scopes: scopes.to_vec(), ttl };
    let kind = AskKind::Permission {
        tool: "Bash".into(),
        subject: "cargo test".into(),
        rememberable,
        disclosed: Default::default(),
        consent,
    };
    Pending::new(AgentAsk { id: AskId("a".into()), kind })
}

fn labels(ask: &Pending) -> Vec<String> {
    ask.choices().into_iter().map(|choice| choice.label).collect()
}

#[test]
fn always_says_how_long_it_lasts_and_every_narrower_consent_is_offered() {
    let ask = permission_ask(true, &[Scope::Session, Scope::Always], Some(30 * DAY));
    assert_eq!(
        labels(&ask),
        [
            "Yes",
            "Yes, and don't ask again this session",
            "Yes, and don't ask again for 30 days",
            "No, and tell the agent what to do instead"
        ]
    );
    let chosen = |key: char| permission_ask(true, &[Scope::Session, Scope::Always], None).key(Key::Char(key));
    assert_eq!(chosen('2'), Some(Decision::AllowFor(Consent::to(Scope::Session))));
    assert_eq!(chosen('3'), Some(Decision::AllowAlways));
    assert_eq!(chosen('a'), Some(Decision::AllowAlways));
    assert_eq!(labels(&permission_ask(true, &[], None))[1], "Yes, and don't ask again");
}

#[test]
fn no_with_a_note_tells_the_agent_what_to_do_instead() {
    let mut ask = permission_ask(true, &[], None);
    assert_eq!(ask.key(Key::Char('3')), None, "the note is typed next");
    for c in "use nextest".chars() {
        assert_eq!(ask.key(Key::Char(c)), None, "letters are the note, not shortcuts");
    }
    ask.key(Key::Backspace);
    ask.write("t now");
    assert_eq!(ask.key(Key::Enter), Some(Decision::DenyWith("use nextest now".into())));
    let mut empty = permission_ask(true, &[], None);
    empty.key(Key::Char('3'));
    assert_eq!(empty.key(Key::Enter), Some(Decision::Deny), "nothing typed is a plain no");
    assert_eq!(permission_ask(true, &[], None).key(Key::Char('n')), Some(Decision::Deny), "n says no at once");
}

#[test]
fn a_permission_is_decided_by_letter_or_by_choice() {
    assert_eq!(permission_ask(true, &[], None).key(Key::Char('y')), Some(Decision::Allow));
    assert_eq!(permission_ask(false, &[], None).key(Key::Char('a')), None, "nothing to remember");
    assert_eq!(permission_ask(false, &[], None).key(Key::Esc), Some(Decision::Deny));
    let mut ask = permission_ask(false, &[], None);
    assert_eq!(ask.choices().len(), 2);
    ask.key(Key::Down);
    assert_eq!(ask.key(Key::Enter), None, "no opens the note");
    assert_eq!(ask.key(Key::Enter), Some(Decision::Deny));
}

#[test]
fn a_plan_is_approved_in_a_mode_or_kept_planning() {
    let plan = || Pending::new(AgentAsk { id: AskId("p".into()), kind: AskKind::Plan { plan: "## Plan".into() } });
    assert_eq!(plan().key(Key::Enter), Some(Decision::Approve(PermissionMode::Auto)));
    assert_eq!(plan().key(Key::Char('2')), Some(Decision::Approve(PermissionMode::Ask)));
    assert_eq!(plan().key(Key::Char('3')), Some(Decision::Approve(PermissionMode::Plan)));
    assert_eq!(plan().key(Key::Esc), Some(Decision::Deny), "esc keeps planning");
    let mut ask = plan();
    ask.key(Key::Up);
    assert_eq!(ask.key(Key::Enter), None, "up from the first wraps to keep planning, which says what to change");
    ask.write("smaller");
    assert_eq!(ask.key(Key::Enter), Some(Decision::DenyWith("smaller".into())));
}

fn question(text: &str, multi: bool) -> Question {
    let options = ["one", "two", "three"]
        .map(|label| domain::Choice { label: label.into(), description: String::new() })
        .to_vec();
    Question { header: text.into(), text: text.into(), options, multi }
}

fn questions(all: Vec<Question>) -> Pending {
    Pending::new(AgentAsk { id: AskId("q".into()), kind: AskKind::Questions(all) })
}

#[test]
fn questions_are_answered_one_after_another() {
    let mut ask = questions(vec![question("Which?", false), question("Which ones?", true)]);
    assert_eq!(ask.key(Key::Char('2')), None, "the first is answered, the second remains");
    assert_eq!(labels(&ask), ["one", "two", "three", SOMETHING_ELSE]);
    ask.key(Key::Char('3'));
    ask.key(Key::Char('1'));
    ask.key(Key::Char(' '));
    assert!(!ask.marked(0) && ask.marked(2), "space toggles the one under the cursor");
    ask.key(Key::Char(' '));
    assert_eq!(ask.key(Key::Enter), Some(Decision::Answer(vec![vec![1], vec![0, 2]])));
}

#[test]
fn an_answer_in_words_goes_with_the_ones_picked_before_it() {
    let mut ask = questions(vec![question("Which?", false), question("Why?", false)]);
    ask.key(Key::Char('2'));
    assert_eq!(ask.key(Key::Char('4')), None, "the answer is typed next");
    assert_eq!(ask.key(Key::Enter), None, "an empty one goes back to the choices");
    ask.key(Key::Char('4'));
    ask.write("because");
    assert_eq!(ask.key(Key::Enter), Some(Decision::DenyWith("Which? two\nWhy? because".into())));

    let mut alone = questions(vec![question("Which?", true)]);
    alone.key(Key::Char('4'));
    alone.write("none of them");
    assert_eq!(alone.key(Key::Enter), Some(Decision::DenyWith("none of them".into())));

    let mut back = questions(vec![question("Which?", false)]);
    back.key(Key::Char('4'));
    assert_eq!(back.key(Key::Esc), None, "esc leaves the typing");
    assert_eq!(back.key(Key::Char('1')), Some(Decision::Answer(vec![vec![0]])));
}
