use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use domain::factory::Finding;
use domain::workflow::{ItemId, WorkflowEvent};
use serde_json::{Value, json};
use store::{Notice, Pending, Store};

use crate::api::Orchestrator;
use crate::config::Config;
use crate::error::{Error, Result};
use crate::platform_events::Told;
use crate::progress::Progress;
use crate::shared::Shared;

const SUBJECT: &str = "notices";
const PROGRESS: &str = "progress";
const OBSERVE: &str = "observe";
const FINDING: &str = "finding";
const AGAIN: Duration = Duration::from_secs(1);
const IDLE: Duration = Duration::from_secs(3600);

#[derive(Debug, Default)]
pub struct Notices {
    own: Mutex<HashSet<(String, String)>>,
    waiting: tokio::sync::Notify,
}

impl Notices {
    pub fn told(&self, notices: &[Notice], remember: bool) {
        if notices.is_empty() {
            return;
        }
        if remember {
            let mut own = self.own.lock().unwrap_or_else(PoisonError::into_inner);
            own.extend(notices.iter().map(|notice| (notice.topic.to_owned(), notice.subject.clone())));
        }
        self.hurry();
    }

    pub fn hurry(&self) {
        self.waiting.notify_one();
    }

    fn is_own(&self, notice: &Pending) -> bool {
        let own = self.own.lock().unwrap_or_else(PoisonError::into_inner);
        own.contains(&(notice.topic.clone(), notice.subject.clone()))
    }

    fn settled(&self, notice: &Pending) {
        let mut own = self.own.lock().unwrap_or_else(PoisonError::into_inner);
        own.remove(&(notice.topic.clone(), notice.subject.clone()));
    }
}

pub fn of(config: &Config, item: &ItemId, version: u64, events: &[WorkflowEvent]) -> Vec<Notice> {
    let after = version + u64::try_from(events.len()).unwrap_or(0);
    let mut found = Vec::new();
    if config.factory.enabled && crate::factory::relevant(events) {
        let subject = format!("{item}/{after}");
        found.push(Notice { topic: OBSERVE, subject, item: item.to_string(), data: String::new() });
    }
    for progress in crate::progress::told(config.platform, item, after, events) {
        let data = json!({
            "kind": progress.kind, "part": progress.told.part, "data": progress.told.data, "version": progress.version,
        });
        let subject = format!("{}/{}", progress.kind, progress.id());
        found.push(Notice { topic: PROGRESS, subject, item: item.to_string(), data: data.to_string() });
    }
    found
}

pub fn of_finding(finding: &Finding) -> Notice {
    Notice {
        topic: FINDING,
        subject: finding.id.clone(),
        item: finding.item.to_string(),
        data: serde_json::to_string(finding).unwrap_or_default(),
    }
}

fn progress_of(config: &Config, notice: &Pending) -> Option<Progress> {
    let data: Value = serde_json::from_str(&notice.data).ok()?;
    let kind = config.platform.iter().map(|known| known.name).find(|name| data["kind"] == *name)?;
    Some(Progress {
        item: ItemId::from(notice.item.as_str()),
        kind,
        told: Told { part: data["part"].as_str()?.to_owned(), data: data["data"].clone() },
        version: data["version"].as_u64()?,
    })
}

fn handled(shared: &Arc<Shared>, notice: &Pending) -> Result<()> {
    match notice.topic.as_str() {
        PROGRESS => match progress_of(&shared.config, notice) {
            Some(progress) => match Orchestrator::of(Arc::clone(shared)).announce(&progress) {
                Err(Error::UnknownItem(_)) => Ok(()),
                announced => announced.map(|_| ()),
            },
            None => Ok(()),
        },
        OBSERVE => crate::factory::observe(shared, &ItemId::from(notice.item.as_str())),
        FINDING => match serde_json::from_str::<Finding>(&notice.data) {
            Ok(finding) => crate::factory::launched(shared, &finding),
            Err(_) => Ok(()),
        },
        _ => Ok(()),
    }
}

fn mine(shared: &Shared, notice: &Pending) -> bool {
    !shared.config.focused || (notice.topic == PROGRESS && shared.notices.is_own(notice))
}

fn settle(store: &Store, notice: &Pending, done: &Result<()>) -> Result<bool> {
    let Err(error) = done else {
        store.settle_notice(notice)?;
        return Ok(true);
    };
    if error.lost() {
        return Ok(false);
    }
    tracing::warn!(item = %notice.item, topic = %notice.topic, %error, "what an item told could not be followed up");
    Ok(!store.postpone_notice(notice)?)
}

fn drained(shared: &Arc<Shared>) -> Result<bool> {
    let mut left = false;
    loop {
        let pending: Vec<Pending> =
            shared.store.pending_notices()?.into_iter().filter(|notice| mine(shared, notice)).collect();
        if pending.is_empty() {
            return Ok(left);
        }
        for notice in pending {
            let done = handled(shared, &notice);
            if settle(&shared.store, &notice, &done)? {
                shared.notices.settled(&notice);
            } else {
                left = true;
            }
        }
        if left {
            return Ok(true);
        }
    }
}

async fn drain(shared: &Arc<Shared>) -> bool {
    let worker = Arc::clone(shared);
    let work = async move {
        let fence = store::fence::current();
        tokio::task::spawn_blocking(move || store::fence::inside(fence, || drained(&worker))).await
    };
    let servers = shared.config.servers.as_ref().filter(|_| !shared.config.focused);
    match sync::alone(&shared.store, servers, SUBJECT, work).await {
        Some(Ok(Ok(left))) => left,
        Some(Ok(Err(error))) => {
            tracing::warn!(%error, "what the items told could not be followed up");
            true
        }
        Some(Err(_)) | None => false,
    }
}

pub fn watch(shared: &Arc<Shared>) {
    let shared = Arc::clone(shared);
    let owner = Arc::clone(&shared);
    let idle = owner.config.servers.as_ref().map_or(IDLE, |servers| servers.hold);
    owner.spawn(async move {
        let mut left = drain(&shared).await;
        loop {
            let wait = if left { AGAIN } else { idle };
            let _ = tokio::time::timeout(wait, shared.notices.waiting.notified()).await;
            left = drain(&shared).await;
        }
    });
}
