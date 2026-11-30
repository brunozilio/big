use std::path::Path;

use super::allowed::Behavior;
use super::{Call, Effect, Guard, Judgement, PolicyContext, Reason, Remembered, Standing, Verdict};
use crate::PermissionMode;
use crate::operation::Operation;

#[derive(Debug, Clone, Copy)]
pub struct PolicyEngine;

struct Stood {
    standing: Standing,
    subject: String,
    guarded: Option<(std::path::PathBuf, Guard)>,
}

impl PolicyEngine {
    pub fn decide(call: &Call<'_>, cx: &PolicyContext<'_>) -> Verdict {
        Self::judge(call, cx).verdict
    }

    pub fn judge(call: &Call<'_>, cx: &PolicyContext<'_>) -> Judgement {
        let mut judgement = weighed(call, cx);
        if call.effects.iter().any(Effect::asked_every_time)
            && let Verdict::Ask { rememberable, .. } = &mut judgement.verdict
        {
            *rememberable = false;
        }
        judgement.verdict = cx.bounds.hard.tightened(call, judgement.verdict);
        judgement
    }
}

fn weighed(call: &Call<'_>, cx: &PolicyContext<'_>) -> Judgement {
    let stood = standing(call, cx);
    if let Some(folder) = read_only_write(call, cx) {
        let verdict = Verdict::Deny(format!(
            "{} is a read-only repository: read it, but never create, change or delete files in it.",
            folder.display()
        ));
        return Judgement { verdict, standing: stood.standing, subject: stood.subject, guarded: stood.guarded };
    }
    if let Some(verdict) = declared(call, cx, by_the_list(call, cx, stood.standing)) {
        return Judgement { verdict, standing: stood.standing, subject: stood.subject, guarded: stood.guarded };
    }
    let planned = cx.mode() == PermissionMode::Plan && (only_commands(call) || super::only_fetch(call.effects));
    let browses = cx.mode() == PermissionMode::Plan && super::only_devices(call.effects);
    let mode = if browses { PermissionMode::Auto } else { cx.mode() };
    let forgotten = Remembered::default();
    let again = call.effects.iter().any(Effect::asked_every_time);
    let remembered = if again { &forgotten } else { cx.remembered };
    let decided = by_mode(mode, stood.standing, call.tool, &stood.subject, remembered);
    let verdict = match if planned { Verdict::Allow } else { decided } {
        Verdict::Ask { .. } => {
            let reason = match (&stood.guarded, stood.standing) {
                (Some((path, guard)), _) => Reason::Guarded { path: path.clone(), guard: *guard },
                (None, Standing::ReadsOutside) => Reason::Outside(stood.subject.clone().into()),
                (None, _) => Reason::Mode,
            };
            Verdict::Ask { rememberable: reason.rememberable(), reason }
        }
        settled => settled,
    };
    Judgement { verdict, standing: stood.standing, subject: stood.subject, guarded: stood.guarded }
}

fn operations<'a>(call: &'a Call<'_>) -> impl Iterator<Item = &'a Operation> {
    call.effects.iter().filter_map(|effect| match effect {
        Effect::Operation(operation) => Some(operation),
        _ => None,
    })
}

fn strictly(call: &Call<'_>) -> Option<String> {
    let strict: Vec<&Operation> = operations(call).filter(|operation| operation.strict()).collect();
    if strict.is_empty() {
        return None;
    }
    let mut kinds: Vec<&str> =
        strict.iter().flat_map(|operation| operation.effects.iter()).map(|kind| kind.word()).collect();
    kinds.sort_unstable();
    kinds.dedup();
    Some(format!("declares {}", kinds.join(", ")))
}

fn declared(call: &Call<'_>, cx: &PolicyContext<'_>, listed: Option<Verdict>) -> Option<Verdict> {
    if matches!(listed, Some(Verdict::Deny(_))) || cx.mode() == PermissionMode::Plan {
        return listed;
    }
    let allowed = matches!(listed, Some(Verdict::Allow))
        || cx.allowed.is_some_and(|allowed| allowed.verdict(call) == Some(Behavior::Allow));
    if operations(call).any(Operation::refused) && !allowed {
        return Some(Verdict::Deny(format!(
            "{} is declared not to run unless your permission list allows it.",
            call.tool
        )));
    }
    let Some(why) = strictly(call) else { return listed };
    let overrode = allowed || cx.remembered.allows(call.tool, Standing::Acts, call.subject);
    Some(Verdict::Ask { reason: Reason::Declared { why, overrode }, rememberable: false })
}

fn read_only_write<'a>(call: &Call<'_>, cx: &'a PolicyContext<'_>) -> Option<&'a std::path::PathBuf> {
    call.effects.iter().find_map(|effect| match effect {
        Effect::WritePath(place) => cx.bounds.read_only_holding(&place.real),
        _ => None,
    })
}

fn by_the_list(call: &Call<'_>, cx: &PolicyContext<'_>, standing: Standing) -> Option<Verdict> {
    let allowed = cx.allowed?;
    if let Some(verdict) = super::gate::listed(call, allowed) {
        return Some(verdict);
    }
    let listed = allowed.verdict(call);
    if standing != Standing::Acts {
        return None;
    }
    let plannable = only_commands(call) || super::only_fetch(call.effects) || super::only_devices(call.effects);
    if cx.mode() == PermissionMode::Plan && !plannable {
        return None;
    }
    Some(if listed == Some(Behavior::Allow) {
        Verdict::Allow
    } else {
        Verdict::Ask { reason: Reason::Mode, rememberable: true }
    })
}

fn only_commands(call: &Call<'_>) -> bool {
    let runs = call.effects.iter().any(|effect| matches!(effect, Effect::Exec(_)));
    let only = call
        .effects
        .iter()
        .all(|effect| matches!(effect, Effect::Exec(_)) || !(effect.acts() || effect.changes_files()));
    runs && only
}

fn shown(path: &Path) -> String {
    path.display().to_string()
}

fn standing(call: &Call<'_>, cx: &PolicyContext<'_>) -> Stood {
    let outside = call.effects.iter().find_map(|effect| match effect {
        Effect::ReadPath(place) | Effect::ReadTree(place) if !cx.bounds.may_read(&place.real) => Some(place),
        _ => None,
    });
    let guarded = call.effects.iter().find_map(|effect| match effect {
        Effect::WritePath(place) => cx.bounds.guard(&place.real).map(|guard| (place.real.clone(), guard)),
        _ => None,
    });
    let plain = |standing| Stood { standing, subject: call.subject.to_owned(), guarded: None };
    if call.effects.iter().any(Effect::acts) {
        return plain(Standing::Acts);
    }
    match (outside, guarded) {
        (Some(place), _) => Stood { standing: Standing::ReadsOutside, subject: shown(&place.written), guarded: None },
        (None, Some((path, guard))) => {
            Stood { standing: Standing::EditsGuarded, subject: shown(&path), guarded: Some((path, guard)) }
        }
        (None, None) if call.effects.iter().any(Effect::changes_files) => plain(Standing::Edits),
        (None, None) => plain(Standing::Reads),
    }
}

fn by_mode(mode: PermissionMode, standing: Standing, tool: &str, subject: &str, remembered: &Remembered) -> Verdict {
    let ask = || Verdict::Ask { reason: Reason::Mode, rememberable: true };
    match (mode, standing) {
        (_, Standing::Reads) => Verdict::Allow,
        (_, Standing::ReadsOutside) if remembered.allows(tool, standing, subject) => Verdict::Allow,
        (_, Standing::ReadsOutside) => ask(),
        (PermissionMode::Plan, _) => Verdict::Deny(format!(
            "{tool} is not available while planning: only read and search now, then present the plan."
        )),
        (PermissionMode::Auto, Standing::Edits) => Verdict::Allow,
        _ if remembered.allows(tool, standing, subject) => Verdict::Allow,
        _ => ask(),
    }
}
