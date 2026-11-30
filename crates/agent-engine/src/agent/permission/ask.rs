use crossbeam_channel::RecvError;
use domain::operation::Disclosed;
use domain::permission::consent::{self, Asked};
use domain::permission::{Allowed, AskOutcome, Behavior, Consent, Effect, Judgement, Offer, Reach, Reason, Rule, Scope};
use domain::permission::{Source, Standing, Surface, Via, allowed};
use domain::{AgentAsk, AskId, AskKind, Decision, EngineEvent};
use serde_json::Value;

use super::{Asking, Called};
use crate::agent::Agent;
use crate::conduct::{Told, told};
use crate::tools::Outcome;

impl Agent<'_> {
    pub(super) fn ask_permission(
        &self,
        asking: &Asking<'_>,
        shown: &str,
        rememberable: bool,
        reason: &Reason,
    ) -> Outcome {
        let Asking { id, tool, called, .. } = *asking;
        let Called { name, input, effects, .. } = *called;
        self.notify(
            "permission_prompt",
            &format!("{brand_name} needs your permission to use {name}", brand_name = brand::NAME),
        );
        let mut disclosed = Disclosed::of(effects.iter().filter_map(|effect| match effect {
            Effect::Operation(operation) => Some(operation),
            _ => None,
        }));
        if let Reason::Declared { overrode, .. } = reason {
            disclosed.strict = true;
            disclosed.revoked_grant = *overrode;
        }
        let offer = offered(asking, rememberable);
        let rememberable = !offer.is_empty();
        let consent = offer.clone();
        let kind =
            AskKind::Permission { tool: name.to_owned(), subject: shown.to_owned(), rememberable, disclosed, consent };
        let decided = self.asked_relaying(id, kind, Some(input));
        if matches!(reason, Reason::Two(_))
            && matches!(
                decided,
                Ok(Decision::Allow
                    | Decision::AllowAlways
                    | Decision::AllowFor(_)
                    | Decision::Answer(_)
                    | Decision::Approve(_))
            )
        {
            self.approved_the_pair();
        }
        match decided {
            Ok(Decision::Allow | Decision::Answer(_) | Decision::Approve(_)) => self.went_ahead(id, tool, input),
            Ok(Decision::AllowAlways) => {
                if let Some(scope) = offer.widest() {
                    self.consented(asking, Consent::to(scope), &offer);
                }
                self.went_ahead(id, tool, input)
            }
            Ok(Decision::AllowFor(chosen)) => {
                if let Some(chosen) = offer.takes(chosen) {
                    self.consented(asking, chosen, &offer);
                }
                self.went_ahead(id, tool, input)
            }
            Ok(Decision::Deny) => self.refused(name, told(&Told::new(AskOutcome::Declined, Surface::Chat, name))),
            Ok(Decision::DenyWith(note)) => {
                self.refused(name, told(&Told::new(AskOutcome::Declined, Surface::Chat, name).note(&note)))
            }
            Err(_) => Outcome::error(told(&Told::new(AskOutcome::Expired, Surface::Chat, name))),
        }
    }

    fn consented(&self, asking: &Asking<'_>, chosen: Consent, offer: &Offer) {
        let Judgement { standing, subject, .. } = asking.judgement;
        match chosen.scope {
            Scope::Once => {}
            Scope::Turn if chosen.ttl.is_some() => {}
            Scope::Turn => {
                self.control.remember(|remembered| remembered.remember(asking.called.name, *standing, subject))
            }
            scope => self.granted(asking, scope, chosen.lasting(offer)),
        }
    }

    fn granted(&self, asking: &Asking<'_>, scope: Scope, ttl: Option<u64>) {
        let session = &self.workspace.session_id;
        let within = Reach::session(session).within(scope);
        if scope != Scope::Always && within.is_none() {
            return;
        }
        let Some(now) = allowed::now() else { return };
        let expires_at = ttl.map(|seconds| now.saturating_add(seconds.saturating_mul(1000)));
        let source = Source { session: Some(session.clone()), ..Source::new(Via::Approval, now) };
        let learned = Allowed::learned(&asking.called.call());
        allowed::change(|allowed| {
            for grant in learned.into_iter().rev() {
                let rule = Rule {
                    scope: within.clone(),
                    expires_at,
                    source: Some(source.clone()),
                    ..Rule::new(grant, Behavior::Allow)
                };
                allowed.consented(rule);
            }
        });
    }

    pub(in crate::agent) fn asked(&self, call: &str, kind: AskKind) -> Result<Decision, RecvError> {
        self.asked_relaying(call, kind, None)
    }

    fn asked_relaying(&self, call: &str, kind: AskKind, input: Option<&Value>) -> Result<Decision, RecvError> {
        let ask = AskId(format!("ask-{}-{call}", uuid::Uuid::new_v4()));
        let mut answer = self.control.open(ask.clone());
        let relayed = match (&kind, input) {
            (AskKind::Permission { tool, subject, .. }, Some(input)) => Some((tool.clone(), subject.clone(), input)),
            _ => None,
        };
        (self.emit)(EngineEvent::Asked(AgentAsk { id: ask.clone(), kind }));
        let _relay = relayed.and_then(|(tool, subject, input)| {
            let client = self.workspace.credentials.client;
            crate::mcp::channel_relay::ask(client, call, &tool, &subject, input, self.control.answerer(&ask))
        });
        let answer = answer.recv();
        if let Ok(decision) = &answer {
            (self.emit)(EngineEvent::Answered { ask, decision: decision.clone() });
        }
        answer
    }

    pub(in crate::agent) fn notify(&self, kind: &str, message: &str) {
        let input = serde_json::json!({ "message": message, "notification_type": kind });
        if let Err(error) = self.workspace.hooks.run(crate::hooks::HookEvent::Notification, kind, input, self.workspace)
        {
            tracing::warn!(%error, "a Notification hook failed");
        }
    }
}

fn offered(asking: &Asking<'_>, rememberable: bool) -> Offer {
    let called = asking.called;
    let free_text =
        called.effects.iter().any(|effect| matches!(effect, Effect::Operation(operation) if operation.free_text));
    let standing = asking.judgement.standing;
    let listed =
        standing == Standing::Acts && allowed::everything().is_some() && !Allowed::learned(&called.call()).is_empty();
    let asked = Asked { standing, rememberable, free_text, listed };
    consent::offered(asked, crate::consent::policy().always(called.name))
}
