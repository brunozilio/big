use super::{AiRule, Facts, Pick, Routing, RoutingBook, Skipped, Spread, Standing};

pub type Check<'a> = dyn Fn(Option<&str>, &str) -> Standing + 'a;
pub type Turn<'a> = dyn Fn(&str) -> u64 + 'a;

struct Kept {
    account: String,
    standing: Standing,
}

fn usable(
    book: &RoutingBook,
    rule: &AiRule,
    model: Option<&str>,
    check: &Check<'_>,
    routing: &mut Routing,
) -> Vec<Kept> {
    let mut kept: Vec<Kept> = Vec::new();
    for account in book.expand(&rule.uses) {
        if routing.accounts.contains(&account) {
            continue;
        }
        let standing = check(model, &account);
        match standing.skip(book.cap(&account), book.window(&account)) {
            Some(skip) if !routing.skipped.iter().any(|skipped| skipped.account == account) => {
                routing.skipped.push(Skipped { account, rule: rule.id.clone(), skip });
            }
            Some(_) => {}
            None => kept.push(Kept { account, standing }),
        }
    }
    kept
}

fn spread(mut kept: Vec<Kept>, book: &RoutingBook, rule: &AiRule, turn: &Turn<'_>) -> Vec<String> {
    match rule.spread {
        Spread::Order => {}
        Spread::Rotate if !kept.is_empty() => {
            let len = u64::try_from(kept.len()).unwrap_or(1);
            let start = usize::try_from(turn(&rule.id) % len).unwrap_or(0);
            kept.rotate_left(start);
        }
        Spread::Rotate => {}
        Spread::Headroom => {
            let room = |kept: &Kept| kept.standing.headroom(book.cap(&kept.account), book.window(&kept.account));
            kept.sort_by(|a, b| room(b).total_cmp(&room(a)));
        }
    }
    kept.into_iter().map(|kept| kept.account).collect()
}

pub fn resolve(book: &RoutingBook, facts: &Facts, check: &Check<'_>, turn: &Turn<'_>) -> Option<Routing> {
    let matched: Vec<&AiRule> = book.rules.iter().filter(|rule| rule.matches(facts)).collect();
    if matched.is_empty() {
        return None;
    }
    let mut routing = Routing { matched: matched.iter().map(|rule| rule.shown()).collect(), ..Routing::default() };
    for rule in matched {
        if rule.spread == Spread::Rotate {
            routing.rotated.push(rule.id.clone());
        }
        let kept = usable(book, rule, rule.model.as_deref(), check, &mut routing);
        let more = spread(kept, book, rule, turn);
        if more.is_empty() {
            continue;
        }
        if routing.rule.is_none() {
            routing.rule = Some(rule.id.clone());
            routing.model.clone_from(&rule.model);
        }
        routing.skipped.retain(|skipped| !more.contains(&skipped.account));
        let picked = more.iter().map(|account| Pick { account: account.clone(), rule: rule.id.clone(), model: rule.model.clone() });
        routing.picks.extend(picked);
        routing.accounts.extend(more);
    }
    Some(routing)
}
