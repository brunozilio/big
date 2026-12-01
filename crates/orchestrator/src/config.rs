use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use agent_engine::AgentEngine;
use connectors::Connectors;
use domain::effect::RetryPolicy;
use store::Store;

use crate::factory::Factory;
use crate::protocol::{AGENT, CALL, EXEC};
use crate::resources::Resources;

#[derive(Debug, Clone, PartialEq)]
pub struct Timeouts {
    pub agent: Duration,
    pub exec: Duration,
    pub call: Duration,
}

impl Timeouts {
    pub fn of(&self, kind: &str) -> Option<Duration> {
        match kind {
            AGENT => Some(self.agent),
            EXEC => Some(self.exec),
            CALL => Some(self.call),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Limits {
    pub max_parallel_items: usize,
    pub retry: RetryPolicy,
    pub timeouts: Timeouts,
    pub ask_timeout: Duration,
}

fn parsed<T: FromStr>(text: &str, fallback: T) -> T {
    text.trim().parse().unwrap_or(fallback)
}

fn millis(text: &str, fallback: Duration) -> Duration {
    text.trim().parse::<u64>().map_or(fallback, Duration::from_millis)
}

impl Limits {
    pub fn from_config() -> Limits {
        let fallback = RetryPolicy::default();
        Limits {
            max_parallel_items: parsed(brand::server::MAX_PARALLEL_ITEMS.get(), 4).max(1),
            retry: RetryPolicy {
                max: parsed(brand::retry::MAX.get(), fallback.max),
                initial: millis(brand::retry::INITIAL_MS.get(), fallback.initial),
                max_interval: millis(brand::retry::MAX_INTERVAL_MS.get(), fallback.max_interval),
                multiplier: parsed(brand::retry::MULTIPLIER.get(), fallback.multiplier),
                jitter: parsed(brand::retry::JITTER.get(), fallback.jitter),
            },
            timeouts: Timeouts {
                agent: millis(brand::timeouts::AGENT_MS.get(), Duration::from_secs(7200)),
                exec: millis(brand::timeouts::EXEC_MS.get(), Duration::from_secs(1800)),
                call: millis(brand::timeouts::CALL_MS.get(), Duration::from_secs(120)),
            },
            ask_timeout: millis(brand::workflow::ASK_TIMEOUT_MS.get(), Duration::from_secs(1800)),
        }
    }
}

pub type Watch = Arc<dyn Fn(&str, &domain::EngineEvent) + Send + Sync>;

#[derive(Clone)]
pub struct Config {
    pub store: Arc<Store>,
    pub connectors: Arc<Connectors>,
    pub engine: Arc<dyn AgentEngine>,
    pub resources: Resources,
    pub repo: Option<PathBuf>,
    pub data: PathBuf,
    pub server: Option<String>,
    pub limits: Limits,
    pub factory: Factory,
    pub sync: bool,
    pub sync_config: sync::SyncConfig,
    pub schedules: crate::schedules::Schedules,
    pub deadlines: crate::deadlines::Deadlines,
    pub watch: Arc<std::sync::OnceLock<Watch>>,
    pub focused: bool,
    pub platform: crate::platform_events::Table,
    pub objects: objects::Objects,
    pub servers: Option<sync::Servers>,
    pub mail: Option<Arc<crate::mail::Post>>,
    pub places: crate::places::Settings,
    pub capacity: usize,
}

impl fmt::Debug for Config {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Config")
            .field("resources", &self.resources)
            .field("repo", &self.repo)
            .field("data", &self.data)
            .field("server", &self.server)
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

impl Config {
    pub fn new(store: Arc<Store>, connectors: Arc<Connectors>, engine: Arc<dyn AgentEngine>, data: PathBuf) -> Config {
        Config {
            objects: objects::Objects::folder(&data),
            servers: sync::Servers::of(&store),
            store,
            connectors,
            engine,
            resources: Resources::standard(None),
            repo: None,
            data,
            server: None,
            limits: Limits::from_config(),
            factory: Factory::from_config(),
            sync: true,
            sync_config: sync::SyncConfig::from_brand(),
            schedules: crate::schedules::Schedules::from_config(),
            deadlines: crate::deadlines::Deadlines::from_config(),
            watch: Arc::default(),
            focused: false,
            platform: crate::platform_events::EVENTS,
            mail: None,
            places: crate::places::Settings::from_config(),
            capacity: brand::load::CAPACITY.count(0..=100_000, 0),
        }
    }

    #[must_use]
    pub fn with_mail(mut self, mail: Arc<crate::mail::Post>) -> Config {
        self.mail = Some(mail);
        self
    }

    #[must_use]
    pub fn focused(mut self) -> Config {
        self.focused = true;
        self.capacity = 0;
        self.sync = false;
        self
    }

    #[must_use]
    pub fn with_objects(mut self, objects: objects::Objects) -> Config {
        self.objects = objects;
        self
    }

    #[must_use]
    pub fn among(mut self, servers: Option<sync::Servers>) -> Config {
        self.servers = servers;
        self
    }

    #[must_use]
    pub fn with_schedules(mut self, schedules: crate::schedules::Schedules) -> Config {
        self.schedules = schedules;
        self
    }

    #[must_use]
    pub fn in_repo(mut self, repo: PathBuf) -> Config {
        self.resources = Resources::standard(Some(&repo));
        self.repo = Some(repo);
        self
    }

    #[must_use]
    pub fn with_resources(mut self, resources: Resources) -> Config {
        self.resources = resources;
        self
    }

    #[must_use]
    pub fn without_sync(mut self) -> Config {
        self.sync = false;
        self
    }

    #[must_use]
    pub fn with_sync_config(mut self, sync_config: sync::SyncConfig) -> Config {
        self.sync_config = sync_config;
        self
    }

    #[must_use]
    pub fn with_server(mut self, url: impl Into<String>) -> Config {
        self.server = Some(url.into());
        self
    }

    #[must_use]
    pub fn with_factory(mut self, factory: Factory) -> Config {
        self.factory = factory;
        self
    }

    #[must_use]
    pub fn with_limits(mut self, limits: Limits) -> Config {
        self.limits = limits;
        self
    }
}
