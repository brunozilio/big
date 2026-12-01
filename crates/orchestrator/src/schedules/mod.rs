mod calendars;
mod cron;
mod options;

use std::cell::Cell;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use jiff::{ToSpan, Zoned};
use serde_json::{Value, json};
use store::{Application, Repository};

pub use calendars::Calendars;
pub use cron::Cron;
pub(crate) use options::Options;

use crate::api::{Made, Orchestrator};
use crate::error::Result;
use crate::shared::Shared;

pub const KIND: &str = "schedule";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Schedules {
    pub enabled: bool,
    pub tick: Duration,
    pub window: Duration,
}

impl Schedules {
    pub fn from_config() -> Schedules {
        let seconds = |text: &str, fallback: u64| text.trim().parse().unwrap_or(fallback);
        Schedules {
            enabled: true,
            tick: Duration::from_secs(seconds(brand::workflow::SCHEDULE_TICK_SECONDS.get(), 30).max(1)),
            window: Duration::from_secs(seconds(brand::workflow::SCHEDULE_CATCH_UP_MINUTES.get(), 360) * 60),
        }
    }
}

fn minute_of(now: &Zoned) -> Option<Zoned> {
    now.with().second(0).subsec_nanosecond(0).build().ok()
}

pub fn latest(cron: &Cron, now: &Zoned, window: Duration, allowed: impl Fn(&Zoned) -> bool) -> Option<Zoned> {
    let mut at = minute_of(now)?;
    for _ in 0..=window.as_secs() / 60 {
        if cron.matches(at.datetime()) && allowed(&at) {
            return Some(at);
        }
        at = at.checked_sub(1.minute()).ok()?;
    }
    None
}

fn in_zone(now: &Zoned, filter: &Value) -> Zoned {
    let zone = filter["zone"].as_str().filter(|zone| !zone.is_empty());
    zone.and_then(|zone| now.in_tz(zone).ok()).unwrap_or_else(|| now.clone())
}

struct Target {
    application: Application,
    repository: Option<String>,
    label: Option<String>,
}

fn label_of(repository: &Repository, named: Option<&str>) -> String {
    let folder = repository.directory.rsplit(['/', '\\']).find(|part| !part.is_empty()).unwrap_or_default();
    let bound = named.and_then(|kind| repository.bound(kind)).filter(|binding| !binding.value.is_empty());
    bound.map_or_else(|| folder.to_owned(), |binding| binding.value.clone())
}

fn whole(application: Application) -> Target {
    Target { application, repository: None, label: None }
}

fn expand(application: Application, field: Option<&str>, label: Option<&str>) -> Vec<Target> {
    let Some(field) = field else { return vec![whole(application)] };
    if application.bound(field).is_some() {
        return vec![whole(application)];
    }
    let several = application.repositories.len() > 1;
    let chosen = application.repositories.iter().filter(|repository| repository.bound(field).is_some());
    chosen
        .map(|repository| Target {
            application: Application { repositories: vec![repository.clone()], ..application.clone() },
            repository: Some(repository.id.clone()),
            label: several.then(|| label_of(repository, label)),
        })
        .collect()
}

fn chosen(filter: &Value, scope: Option<&Application>, only_here: bool) -> Vec<Option<Target>> {
    let wanted = &filter["applications"];
    let everywhere = wanted.is_null() || wanted == &json!(false);
    match scope {
        None if everywhere => vec![None],
        None => Vec::new(),
        Some(application) if everywhere => {
            if only_here { vec![Some(whole(application.clone()))] } else { Vec::new() }
        }
        Some(application) => {
            let label = filter["label"].as_str().filter(|kind| !kind.is_empty());
            expand(application.clone(), wanted.as_str(), label).into_iter().map(Some).collect()
        }
    }
}

fn subject_of(workflow: &str, target: Option<&Target>, slot: &Zoned) -> String {
    let owner = match target {
        Some(Target { application, repository: Some(repository), .. }) => format!("{}/{repository}", application.id),
        Some(target) => target.application.id.clone(),
        None => "-".to_owned(),
    };
    format!("{KIND}:{workflow}:{owner}:{}", slot.strftime("%Y-%m-%dT%H:%M"))
}

fn input_of(
    shared: &Shared,
    workflow: &str,
    filter: &Value,
    options: &Options,
    target: Option<&Target>,
    slot: &Zoned,
) -> Value {
    let subject = subject_of(workflow, target, slot);
    let named = filter["title"].as_str().filter(|title| !title.trim().is_empty()).unwrap_or(workflow);
    let day = slot.strftime("%Y-%m-%d").to_string();
    let owner = target.map(|target| match &target.label {
        Some(label) => format!("{} · {label}", target.application.name),
        None => target.application.name.clone(),
    });
    let title = match owner {
        Some(owner) => format!("{named} · {owner} · {day}"),
        None => format!("{named} · {day}"),
    };
    let mut source = json!({ "kind": KIND, "subject": subject });
    if let Some(repository) = target.and_then(|target| target.repository.as_ref()) {
        source["repository"] = json!(repository);
    }
    let mut input = Value::Object(options.input.clone());
    input["title"] = json!(title);
    input[KIND] =
        json!({ "subject": subject, "cron": filter["cron"], "slot": slot.timestamp().to_string(), "day": day });
    input["sources"] = json!([source]);
    if let Some(target) = target {
        input["application"] = crate::provenance::snapshot(&shared.store, &target.application);
    }
    if let Some(repository) = target.and_then(|target| target.repository.as_ref()) {
        input[crate::application::TARGETED] = json!([repository]);
    }
    input
}

struct Tick<'a> {
    now: &'a Zoned,
    shared: &'a [String],
    calendars: &'a Calendars,
    seen: Vec<String>,
}

type Found = (String, Value);

impl Orchestrator {
    pub fn tick_schedules(&self, now: &Zoned) -> Result<usize> {
        self.tick_schedules_with(now, &Calendars::default())
    }

    pub fn tick_schedules_with(&self, now: &Zoned, calendars: &Calendars) -> Result<usize> {
        let existing = self.shared.store.items()?;
        let seen = existing.iter().filter_map(|item| item.input[KIND]["subject"].as_str()).map(str::to_owned);
        let shared = self.workflows();
        let mut tick = Tick { now, shared: &shared, calendars, seen: seen.collect() };
        let mut created = self.tick_in(None, &mut tick)?;
        for application in self.shared.store.applications()? {
            created += self.tick_in(Some(&application), &mut tick)?;
        }
        Ok(created)
    }

    fn scheduled_in(&self, scope: Option<&Application>) -> Vec<Found> {
        let within = scope.map_or(Value::Null, |application| json!({ "application": { "id": application.id } }));
        let mut found = Vec::new();
        for workflow in self.workflows_within(&within) {
            let Some(shape) = self.shape_within(&workflow, &within) else { continue };
            let triggers = shape["triggers"].as_array().into_iter().flatten().filter(|on| on["kind"] == KIND);
            found.extend(triggers.map(|trigger| (workflow.clone(), trigger["filter"].clone())));
        }
        found
    }

    fn calendar_owners(&self) -> Result<BTreeSet<String>> {
        let mut found = self.scheduled_in(None);
        for application in self.shared.store.applications()? {
            found.extend(self.scheduled_in(Some(&application)));
        }
        let kept = found.iter().filter(|(_, filter)| filter["businessDays"] == json!(true));
        kept.map(|(workflow, _)| self.scheduled_owner(workflow)).collect()
    }

    fn scheduled_owner(&self, workflow: &str) -> Result<String> {
        Ok(crate::owners::workflow_identity(&self.shared.store, workflow, domain::principal::LOCAL_USER)?)
    }

    fn due(&self, workflow: &str, filter: &Value, options: &Options, tick: &Tick<'_>) -> Result<Option<Zoned>> {
        let cron = match Cron::parse(filter["cron"].as_str().unwrap_or_default()) {
            Ok(cron) => cron,
            Err(error) => {
                tracing::warn!(%workflow, %error, "the workflow schedule is not a valid cron expression");
                return Ok(None);
            }
        };
        let owner = if options.business_days { Some(self.scheduled_owner(workflow)?) } else { None };
        let unknown = Cell::new(false);
        let allowed = |slot: &Zoned| {
            let business = match &owner {
                None => Some(true),
                Some(owner) => tick.calendars.business_day(owner, slot.date()),
            };
            unknown.set(unknown.get() || business.is_none());
            options.in_force(slot) && business == Some(true)
        };
        let slot = latest(&cron, &in_zone(tick.now, filter), self.shared.config.schedules.window, allowed);
        if slot.is_none() && unknown.get() {
            tracing::warn!(%workflow, "the schedule waits: whether the day is a business day is not known yet");
        }
        Ok(slot)
    }

    fn tick_in(&self, scope: Option<&Application>, tick: &mut Tick<'_>) -> Result<usize> {
        let mut created = 0;
        for (workflow, filter) in self.scheduled_in(scope) {
            let targets = chosen(&filter, scope, !tick.shared.contains(&workflow));
            if targets.is_empty() {
                continue;
            }
            let options = match Options::read(&filter) {
                Ok(options) => options,
                Err(error) => {
                    tracing::warn!(%workflow, %error, "the workflow schedule could not be read");
                    continue;
                }
            };
            let Some(slot) = self.due(&workflow, &filter, &options, tick)? else { continue };
            for target in targets {
                let subject = subject_of(&workflow, target.as_ref(), &slot);
                if tick.seen.contains(&subject) {
                    continue;
                }
                let input = input_of(&self.shared, &workflow, &filter, &options, target.as_ref(), &slot);
                let id = crate::ids::of(KIND, &[&subject]);
                created += usize::from(self.create_as(&workflow, input, Made::known(id))?);
                tick.seen.push(subject);
            }
        }
        Ok(created)
    }
}

pub fn watch(shared: &Arc<Shared>) {
    let schedules = shared.config.schedules;
    if !schedules.enabled {
        return;
    }
    let weak = Arc::downgrade(shared);
    shared.spawn(async move {
        let mut kept = calendars::Kept::default();
        let mut calendars = Calendars::default();
        loop {
            let Some(shared) = weak.upgrade() else { return };
            match ticked(&shared, &mut kept, calendars).await {
                Ok(read) => calendars = read,
                Err(error) => {
                    calendars = Calendars::default();
                    tracing::warn!(%error, "the workflow schedules could not run");
                }
            }
            drop(shared);
            tokio::time::sleep(schedules.tick).await;
        }
    });
}

async fn ticked(shared: &Arc<Shared>, kept: &mut calendars::Kept, calendars: Calendars) -> Result<Calendars> {
    let orchestrator = Orchestrator::of(Arc::clone(shared));
    let now = Zoned::now();
    let at = now.clone();
    let run = move || -> Result<BTreeSet<String>> {
        orchestrator.tick_schedules_with(&at, &calendars)?;
        orchestrator.calendar_owners()
    };
    let work = async {
        let fence = store::fence::current();
        tokio::task::spawn_blocking(move || store::fence::inside(fence, run)).await
    };
    let ticked = sync::alone(&shared.store, shared.config.servers.as_ref(), "schedules", work).await;
    let Some(ticked) = ticked else { return Ok(Calendars::default()) };
    let owners = ticked.map_err(|error| crate::error::Error::Script(error.to_string()))??;
    if owners.is_empty() {
        return Ok(Calendars::default());
    }
    Ok(kept.refreshed(shared, owners, &now).await)
}

#[cfg(test)]
mod tests;
