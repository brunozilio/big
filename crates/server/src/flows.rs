use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use connectors::{AccountOption, AuthSpec, Authorization, DeviceCode, Grant, Started};
use database::Claim;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use store::ServerRow;

use crate::ai::AiFlow;
use crate::attachments::random_id;
use crate::auth::session::hashed;
use crate::error::{ApiError, ApiResult};
use crate::peers::{Peers, Together};
use crate::sign_in::{Flow, Stage, Waiting, origin_of};
use crate::state::{Shared, held};

const LASTS: Duration = Duration::from_secs(1800);
const LASTS_MS: i64 = 1_800_000;
const TURN_MS: i64 = 120_000;
const TURN_WITHIN: Duration = Duration::from_secs(10);
const TURN_AGAIN: Duration = Duration::from_millis(100);
const FLOW: &str = "flow";
const STATE: &str = "flow-state";
const ORIGIN: &str = "flow-origin";
const LOOPBACK: &str = "flow-loopback";
const CAPTURED: &str = "flow-captured";

#[derive(Debug, Clone, Serialize, Deserialize)]
enum KeptStage {
    Redirect(Authorization),
    Device(DeviceCode),
    Steps(Started),
    Ai(String),
    Granted(Grant),
    Choose(Grant, Vec<AccountOption>),
    Done(Value),
    Failed(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct KeptFlow {
    provider: String,
    stage: KeptStage,
    method: Option<String>,
    fields: Value,
    owner: String,
    holder: String,
    connection: Option<String>,
}

#[derive(Debug)]
pub struct Turn {
    claim: Option<(Arc<Together>, Claim)>,
}

impl Drop for Turn {
    fn drop(&mut self) {
        if let Some((together, claim)) = &self.claim
            && let Err(error) = claim.release(together.store.database())
        {
            tracing::warn!(%error, "the turn of a sign-in was not given back; it lapses by itself");
        }
    }
}

#[derive(Debug, Default)]
struct Here {
    flows: HashMap<String, (Instant, Flow)>,
    ai: HashMap<String, (Instant, AiFlow)>,
}

#[derive(Debug, Default)]
pub struct Flows {
    here: Mutex<Here>,
    together: Option<Arc<Together>>,
}

fn stage_of(stage: &Stage, me: &str) -> KeptStage {
    match stage {
        Stage::Waiting(Waiting::Redirect { authorization, .. }) => KeptStage::Redirect(authorization.clone()),
        Stage::Waiting(Waiting::Device { code, .. }) => KeptStage::Device(code.clone()),
        Stage::Waiting(Waiting::Steps { started, .. }) => KeptStage::Steps(started.clone()),
        Stage::Waiting(Waiting::Ai(_)) => KeptStage::Ai(me.to_owned()),
        Stage::Waiting(Waiting::Elsewhere(server)) => KeptStage::Ai(server.clone()),
        Stage::Granted(grant) => KeptStage::Granted(grant.clone()),
        Stage::Choose { grant, options } => KeptStage::Choose(grant.clone(), options.clone()),
        Stage::Done(value) => KeptStage::Done(value.clone()),
        Stage::Failed(message) => KeptStage::Failed(message.clone()),
    }
}

fn listens(stage: &Stage) -> Option<String> {
    match stage {
        Stage::Waiting(Waiting::Redirect { sign_in, authorization }) if sign_in.0.listens() => {
            origin_of(&authorization.url)
        }
        _ => None,
    }
}

fn state_of(stage: &Stage) -> Option<&str> {
    match stage {
        Stage::Waiting(Waiting::Redirect { authorization, .. }) => Some(&authorization.state),
        _ => None,
    }
}

fn row(id: &str, body: impl Into<String>) -> ServerRow {
    ServerRow { id: id.to_owned(), holder: String::new(), body: body.into() }
}

impl KeptFlow {
    fn of(flow: &Flow, me: &str) -> KeptFlow {
        KeptFlow {
            provider: flow.provider.clone(),
            stage: stage_of(&flow.stage, me),
            method: flow.method.clone(),
            fields: flow.fields.clone(),
            owner: flow.owner.clone(),
            holder: flow.holder.clone(),
            connection: flow.connection.clone(),
        }
    }

    fn auth(&self, shared: &Shared) -> Option<AuthSpec> {
        let found = crate::sign_in::descriptor(shared, &self.provider).ok()?;
        crate::sign_in::chosen_auth(shared, &found, self.method.as_deref()).ok()
    }

    fn waiting(&self, shared: &Shared) -> Option<Waiting> {
        match (&self.stage, self.auth(shared)?) {
            (KeptStage::Redirect(authorization), AuthSpec::Loopback(sign_in)) => {
                let sign_in = sign_in.entered(&self.fields, shared.language()).ok()?;
                Some(Waiting::Redirect { sign_in, authorization: authorization.clone() })
            }
            (KeptStage::Device(code), AuthSpec::Device(app)) => Some(Waiting::Device { app, code: code.clone() }),
            (KeptStage::Steps(started), AuthSpec::Steps(sign_in)) => {
                Some(Waiting::Steps { sign_in, started: started.clone() })
            }
            _ => None,
        }
    }

    fn stage(&self, shared: &Shared, ai: impl FnOnce(&str) -> Option<Waiting>) -> Option<Stage> {
        Some(match &self.stage {
            KeptStage::Ai(server) => Stage::Waiting(ai(server)?),
            KeptStage::Granted(grant) => Stage::Granted(grant.clone()),
            KeptStage::Choose(grant, options) => Stage::Choose { grant: grant.clone(), options: options.clone() },
            KeptStage::Done(value) => Stage::Done(value.clone()),
            KeptStage::Failed(message) => Stage::Failed(message.clone()),
            KeptStage::Redirect(_) | KeptStage::Device(_) | KeptStage::Steps(_) => {
                Stage::Waiting(self.waiting(shared)?)
            }
        })
    }
}

impl Flows {
    pub fn kept(peers: &Peers) -> Flows {
        let together = peers.together().filter(|together| together.secrets().apart()).cloned();
        Flows { here: Mutex::default(), together }
    }

    pub fn open(&self, provider: &str, waiting: Waiting) -> ApiResult<String> {
        self.open_with(provider, waiting, None, Value::Null)
    }

    pub fn open_with(
        &self,
        provider: &str,
        waiting: Waiting,
        method: Option<&str>,
        fields: Value,
    ) -> ApiResult<String> {
        self.opened(provider, Stage::Waiting(waiting), method, fields)
    }

    pub fn granted(&self, provider: &str, grant: Grant, method: Option<&str>, fields: Value) -> ApiResult<String> {
        self.opened(provider, Stage::Granted(grant), method, fields)
    }

    fn opened(&self, provider: &str, stage: Stage, method: Option<&str>, fields: Value) -> ApiResult<String> {
        let id = random_id()?;
        let flow = Flow {
            provider: provider.to_owned(),
            stage,
            method: method.map(str::to_owned),
            fields,
            owner: domain::principal::LOCAL_USER.to_owned(),
            holder: domain::principal::LOCAL_USER.to_owned(),
            connection: None,
        };
        let mut here = held(&self.here);
        here.flows.retain(|_, (since, _)| since.elapsed() < LASTS);
        here.ai.retain(|_, (since, _)| since.elapsed() < LASTS);
        let Some(together) = &self.together else {
            here.flows.insert(id.clone(), (Instant::now(), flow));
            return Ok(id);
        };
        if let Stage::Waiting(Waiting::Ai(ai)) = &flow.stage {
            here.ai.insert(id.clone(), (Instant::now(), ai.clone()));
        }
        drop(here);
        let sealed = sealed(together, &id, &KeptFlow::of(&flow, &together.id))?;
        together.store.put_server_row(FLOW, &row(&id, sealed), LASTS_MS)?;
        self.found_by(together, &id, &flow.stage)?;
        Ok(id)
    }

    fn found_by(&self, together: &Together, id: &str, stage: &Stage) -> ApiResult<()> {
        if let Some(state) = state_of(stage) {
            together.store.put_server_row(STATE, &row(&hashed(state), id), LASTS_MS)?;
        }
        if let Some(origin) = listens(stage) {
            together.store.put_server_row(ORIGIN, &row(&hashed(&origin), id), LASTS_MS)?;
        }
        Ok(())
    }

    fn stored(&self, together: &Together, id: &str) -> Option<KeptFlow> {
        let row = together.store.server_row(FLOW, id).map_err(|error| tracing::warn!(%error, "a sign-in could not be read"));
        opened(together, id, &row.ok()??.body)
    }

    pub fn get(&self, shared: &Shared, id: &str) -> Option<Flow> {
        let Some(together) = &self.together else {
            let here = held(&self.here);
            return here.flows.get(id).filter(|(since, _)| since.elapsed() < LASTS).map(|(_, flow)| flow.clone());
        };
        let kept = self.stored(together, id)?;
        let stage = kept.stage(shared, |server| {
            if server != together.id {
                return Some(Waiting::Elsewhere(server.to_owned()));
            }
            held(&self.here).ai.get(id).map(|(_, ai)| Waiting::Ai(ai.clone()))
        })?;
        let KeptFlow { provider, method, fields, owner, holder, connection, .. } = kept;
        Some(Flow { provider, stage, method, fields, owner, holder, connection })
    }

    pub fn own(&self, id: &str, person: &str, holder: &str, connection: Option<&str>) -> ApiResult<()> {
        let Some(together) = &self.together else {
            if let Some((_, flow)) = held(&self.here).flows.get_mut(id) {
                person.clone_into(&mut flow.owner);
                holder.clone_into(&mut flow.holder);
                flow.connection = connection.map(str::to_owned);
            }
            return Ok(());
        };
        let turn = self.turn(id).ok_or_else(|| ApiError::failed("the sign-in is already under way"))?;
        let mut kept = self.stored(together, id).ok_or_else(|| ApiError::failed("the sign-in was not kept"))?;
        person.clone_into(&mut kept.owner);
        holder.clone_into(&mut kept.holder);
        kept.connection = connection.map(str::to_owned);
        if put(together, id, &kept, &turn)? { Ok(()) } else { Err(ApiError::failed("the sign-in was not kept")) }
    }

    pub fn set(&self, id: &str, stage: Stage, turn: &Turn) {
        let Some(together) = &self.together else {
            if let Some((_, flow)) = held(&self.here).flows.get_mut(id) {
                flow.stage = stage;
            }
            return;
        };
        let Some(mut kept) = self.stored(together, id) else { return };
        kept.stage = stage_of(&stage, &together.id);
        let set = put(together, id, &kept, turn).and_then(|_| self.found_by(together, id, &stage));
        if let Err(error) = set {
            tracing::warn!(message = %error.message, "the state of a sign-in could not be kept");
        }
    }

    pub fn by_state(&self, state: &str) -> Option<String> {
        let Some(together) = &self.together else {
            let here = held(&self.here);
            return here.flows.iter().find(|(_, (_, flow))| state_of(&flow.stage) == Some(state)).map(|(id, _)| id.clone());
        };
        together.store.server_row(STATE, &hashed(state)).ok().flatten().map(|row| row.body)
    }

    pub fn listening(&self, origin: &str) -> Option<String> {
        let Some(together) = &self.together else {
            let here = held(&self.here);
            let found = here.flows.iter().find(|(_, (_, flow))| listens(&flow.stage).as_deref() == Some(origin));
            return found.map(|(id, _)| id.clone());
        };
        together.store.server_row(ORIGIN, &hashed(origin)).ok().flatten().map(|row| row.body)
    }

    pub fn turn(&self, id: &str) -> Option<Turn> {
        let Some(together) = &self.together else { return Some(Turn { claim: None }) };
        let holder = format!("{}.{}", together.id, uuid::Uuid::new_v4().simple());
        let taken = Claim::take(together.store.database(), &format!("{FLOW}:{id}"), &holder, TURN_MS);
        match taken {
            Ok(claim) => claim.map(|claim| Turn { claim: Some((Arc::clone(together), claim)) }),
            Err(error) => {
                tracing::warn!(%error, "the turn of a sign-in could not be taken");
                None
            }
        }
    }

    pub async fn turn_within(&self, id: &str) -> Option<Turn> {
        let give_up = Instant::now() + TURN_WITHIN;
        loop {
            if let Some(turn) = self.turn(id) {
                return Some(turn);
            }
            if Instant::now() >= give_up {
                return None;
            }
            tokio::time::sleep(TURN_AGAIN).await;
        }
    }

    pub fn relays(&self, key: &str) -> ApiResult<()> {
        let Some(together) = &self.together else { return Ok(()) };
        Ok(together.store.put_server_row(LOOPBACK, &row(&hashed(key), together.id.as_str()), LASTS_MS)?)
    }

    pub fn relayed_by(&self, key: &str) -> Option<String> {
        let together = self.together.as_ref()?;
        let found = together.store.server_row(LOOPBACK, &hashed(key)).ok().flatten()?;
        (found.body != together.id).then_some(found.body)
    }

    pub fn captured(&self, flow: &str, found: &Value) -> bool {
        let Some(together) = &self.together else { return false };
        let kept = together
            .secrets()
            .sealed(flow, &found.to_string())
            .map_err(ApiError::failed)
            .and_then(|text| Ok(together.store.put_server_row(CAPTURED, &row(flow, text), LASTS_MS)?));
        kept.inspect_err(|error| tracing::warn!(message = %error.message, "what a browser captured could not be kept")).is_ok()
    }

    pub fn take_captured(&self, flow: &str) -> Option<Value> {
        let together = self.together.as_ref()?;
        let text = together.store.take_server_row(CAPTURED, flow).ok().flatten()?;
        serde_json::from_str(&together.secrets().unsealed(flow, &text).ok()?).ok()
    }
}

fn sealed(together: &Together, id: &str, flow: &KeptFlow) -> ApiResult<String> {
    let text = serde_json::to_string(flow).map_err(ApiError::failed)?;
    together.secrets().sealed(id, &text).map_err(ApiError::failed)
}

fn opened(together: &Together, id: &str, sealed: &str) -> Option<KeptFlow> {
    let text = together.secrets().unsealed(id, sealed);
    let text = text.map_err(|error| tracing::warn!(%error, "a sign-in could not be opened")).ok()?;
    serde_json::from_str(&text).ok()
}

fn put(together: &Together, id: &str, flow: &KeptFlow, turn: &Turn) -> ApiResult<bool> {
    let Some((_, claim)) = &turn.claim else { return Ok(false) };
    let sealed = sealed(together, id, flow)?;
    Ok(together.store.put_server_row_under(claim, FLOW, &row(id, sealed), LASTS_MS)?)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;
    use store::Store;

    use super::*;
    use crate::peers::testing::together;

    struct Sealing;

    impl app::SecretStore for Sealing {
        fn get(&self, _: domain::SecretId) -> Result<Option<app::Secrets>, String> {
            Ok(None)
        }
        fn delete(&self, _: domain::SecretId) -> Result<(), String> {
            Ok(())
        }
        fn change(&self, _: domain::SecretId, _: &mut app::SecretChange<'_>) -> Result<(), String> {
            Ok(())
        }
        fn sealed(&self, name: &str, text: &str) -> Result<String, String> {
            Ok(format!("{name}:{}", text.chars().rev().collect::<String>()))
        }
        fn unsealed(&self, name: &str, sealed: &str) -> Result<String, String> {
            let text = sealed.strip_prefix(&format!("{name}:")).ok_or("another name")?;
            Ok(text.chars().rev().collect())
        }
    }

    fn servers() -> [Flows; 2] {
        let store = Arc::new(Store::in_memory(0).expect("store"));
        ["a", "b"].map(|id| {
            let mut together = together(id, &store, b"k");
            together.seal_with(Arc::new(Sealing));
            Flows { here: Mutex::default(), together: Some(Arc::new(together)) }
        })
    }

    #[tokio::test]
    async fn one_server_at_a_time_moves_a_sign_in_and_a_turn_given_back_is_free() {
        let [one, two] = servers();
        let held = one.turn("f").expect("free");
        assert!(two.turn("f").is_none());
        assert!(one.turn("f").is_none(), "nor twice on the same one");
        assert!(two.turn("g").is_some());
        drop(held);
        assert!(two.turn("f").is_some());
    }

    #[tokio::test]
    async fn the_server_whose_port_waits_for_a_sign_in_is_known_by_the_others() {
        let [one, two] = servers();
        one.relays("state s").expect("kept");
        assert_eq!(two.relayed_by("state s").as_deref(), Some("a"));
        assert_eq!(one.relayed_by("state s"), None, "it is here");
        assert_eq!(two.relayed_by("state other"), None);
    }

    #[tokio::test]
    async fn what_a_browser_captured_is_sealed_and_taken_once_by_whoever_waits() {
        let [one, two] = servers();
        assert!(one.captured("f", &json!({ "token": "abc" })));
        let kept = one.together.as_ref().and_then(|with| with.store.server_row(CAPTURED, "f").ok().flatten());
        assert!(kept.is_some_and(|row| !row.body.contains("abc")));
        assert_eq!(two.take_captured("f"), Some(json!({ "token": "abc" })));
        assert_eq!(one.take_captured("f"), None);
    }

    #[tokio::test]
    async fn a_sign_in_that_waits_in_a_process_is_kept_by_where_it_waits() {
        let [one, two] = servers();
        let id = one.open("ai", Waiting::Ai(AiFlow::default())).expect("open");
        let with = two.together.clone().expect("together");
        let kept = two.stored(&with, &id).expect("kept");
        assert!(matches!(kept.stage, KeptStage::Ai(ref server) if server == "a"));
        assert!(held(&one.here).ai.contains_key(&id) && !held(&two.here).ai.contains_key(&id));
    }
}
