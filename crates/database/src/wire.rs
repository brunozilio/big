use std::future::{Future, poll_fn};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use futures_util::TryStreamExt;
use rustls_pki_types::CertificateDer;
use rustls_pki_types::pem::PemObject;
use tokio::runtime::Runtime;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::AbortHandle;
use tokio_postgres::types::ToSql;
use tokio_postgres::{AsyncMessage, Client, Connection, NoTls, Row, Socket};

use crate::postgres_db::Password;
use crate::{Error, Limits, Result, Target};

const KEEPALIVES: u32 = 3;
const STRIKES: u32 = 2;
const DOING: &str = "SELECT state, wait_event_type, clock_timestamp() - state_change > interval '2 seconds'
    FROM pg_stat_activity WHERE pid = $1 AND backend_start::TEXT = $2";
const BACKEND: &str = "SELECT pid, backend_start::TEXT FROM pg_stat_activity WHERE pid = pg_backend_pid()";
const ENDED: &str = "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE pid = $1 AND backend_start::TEXT = $2";

pub type Params<'a> = &'a [&'a (dyn ToSql + Sync)];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub channel: String,
    pub text: String,
}

#[derive(Clone)]
pub struct Reach {
    pub target: Target,
    pub password: Option<Password>,
    pub limits: Limits,
    asked: Arc<tokio::sync::Mutex<Option<Instant>>>,
}

pub struct Wire {
    client: Client,
    reach: Reach,
    backend: Option<(i32, String)>,
    asked: bool,
    serving: AbortHandle,
    notes: UnboundedReceiver<Note>,
    lost: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Found {
    Working,
    Doubtful,
    Gone,
}

fn runtime() -> Result<&'static Runtime> {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    static STARTING: Mutex<()> = Mutex::new(());
    if let Some(running) = RUNTIME.get() {
        return Ok(running);
    }
    let _alone: MutexGuard<'_, ()> = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
    if RUNTIME.get().is_none() {
        let made = tokio::runtime::Builder::new_multi_thread().worker_threads(1).thread_name("database").enable_all().build();
        let _ = RUNTIME.set(made.map_err(|error| Error::Setup(error.to_string()))?);
    }
    RUNTIME.get().ok_or_else(|| Error::Setup("the database runtime did not start".to_owned()))
}

fn silent() -> Error {
    Error::Setup("the database stopped answering on this connection".to_owned())
}

fn served<T>(connection: Connection<Socket, T>, told: UnboundedSender<Note>) -> AbortHandle
where
    T: tokio_postgres::tls::TlsStream + Unpin + Send + 'static,
{
    let mut connection = connection;
    let serving = tokio::spawn(async move {
        loop {
            match poll_fn(|context| connection.poll_message(context)).await {
                Some(Ok(AsyncMessage::Notification(note))) => {
                    let _ = told.send(Note { channel: note.channel().to_owned(), text: note.payload().to_owned() });
                }
                Some(Ok(_)) => {}
                Some(Err(_)) | None => return,
            }
        }
    });
    serving.abort_handle()
}

fn trusting(ca_file: &str) -> Result<tokio_postgres_rustls::MakeRustlsConnect> {
    let shown = |error: String| Error::Setup(format!("{ca_file}: {error}"));
    let mut roots = rustls::RootCertStore::empty();
    for certificate in CertificateDer::pem_file_iter(ca_file).map_err(|error| shown(error.to_string()))? {
        let certificate = certificate.map_err(|error| shown(error.to_string()))?;
        roots.add(certificate).map_err(|error| Error::Setup(error.to_string()))?;
    }
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|error| Error::Setup(error.to_string()))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(tokio_postgres_rustls::MakeRustlsConnect::new(tls))
}

impl Reach {
    pub fn new(target: &Target, password: Option<Password>, limits: Limits) -> Self {
        Self { target: target.clone(), password, limits, asked: Arc::default() }
    }

    pub fn open(&self) -> Result<Wire> {
        let password = self.password.as_ref().map(|password| password().map_err(Error::Setup)).transpose()?;
        runtime()?.block_on(self.opened(password))
    }

    fn config(&self, password: Option<String>) -> Result<tokio_postgres::Config> {
        let mut config: tokio_postgres::Config = self.target.url.parse()?;
        if let Some(password) = password {
            config.password(password);
        }
        let limits = &self.limits;
        config.connect_timeout(limits.connect);
        config.tcp_user_timeout(limits.silent);
        config.keepalives_idle(limits.keepalive).keepalives_interval(limits.keepalive / KEEPALIVES);
        config.keepalives_retries(KEEPALIVES);
        let given = config.get_options().unwrap_or_default().to_owned();
        config.options(format!("{} {given}", limits.session()).trim());
        Ok(config)
    }

    async fn opened(&self, password: Option<String>) -> Result<Wire> {
        let config = self.config(password)?;
        let opening = async {
            let (told, notes) = unbounded_channel();
            let ca_file = self.target.ca_file.trim();
            let (client, serving) = if ca_file.is_empty() {
                let (client, connection) = config.connect(NoTls).await?;
                (client, served(connection, told))
            } else {
                let (client, connection) = config.connect(trusting(ca_file)?).await?;
                (client, served(connection, told))
            };
            Ok(Wire { client, reach: self.clone(), backend: None, asked: false, serving, notes, lost: false })
        };
        let opened = tokio::time::timeout(self.limits.connect * 2, opening).await;
        opened.unwrap_or_else(|_| Err(Error::Setup("the database did not answer in time".to_owned())))
    }

    async fn doing(&self, backend: Option<&(i32, String)>) -> Found {
        let mut asked = self.asked.lock().await;
        if asked.is_some_and(|at| at.elapsed() < self.limits.silent) {
            return Found::Doubtful;
        }
        let reach = self.clone();
        let password = match self.password.clone() {
            None => Ok(None),
            Some(password) => tokio::task::spawn_blocking(move || password().map(Some)).await.unwrap_or_else(|_| Err(String::new())),
        };
        let Ok(password) = password else { return Found::Working };
        match reach.state_of(backend, password).await {
            Ok(found) => found,
            Err(Error::Postgres(error)) if error.code().is_some() => Found::Working,
            Err(_) => {
                *asked = Some(Instant::now());
                Found::Doubtful
            }
        }
    }

    async fn state_of(&self, backend: Option<&(i32, String)>, password: Option<String>) -> Result<Found> {
        let wire = self.opened(password).await?;
        let Some((pid, started)) = backend else { return Ok(Found::Working) };
        let Some(row) = wire.client.query_opt(DOING, &[pid, started]).await? else { return Ok(Found::Gone) };
        let text = |at: usize| row.try_get::<_, Option<String>>(at).ok().flatten();
        let still = row.try_get::<_, Option<bool>>(2).ok().flatten() == Some(true);
        Ok(match (text(0).as_deref(), text(1).as_deref()) {
            (Some("active"), Some("Client")) => Found::Doubtful,
            (Some("idle" | "idle in transaction" | "idle in transaction (aborted)"), _) if still => {
                wire.client.execute(ENDED, &[pid, started]).await?;
                Found::Gone
            }
            _ => Found::Working,
        })
    }
}

impl Drop for Wire {
    fn drop(&mut self) {
        if self.lost {
            self.serving.abort();
        }
    }
}

impl Wire {
    pub fn is_closed(&self) -> bool {
        self.lost || self.client.is_closed()
    }

    pub fn is_lost(&self) -> bool {
        self.lost
    }

    async fn known(&mut self) -> Result<()> {
        if self.asked {
            return Ok(());
        }
        let found = tokio::time::timeout(self.reach.limits.silent, self.client.query_opt(BACKEND, &[])).await;
        if let Some(row) = found.map_err(|_| silent())?? {
            self.backend = Some((row.try_get(0)?, row.try_get(1)?));
        }
        self.asked = true;
        Ok(())
    }

    async fn heard<T>(&self, asked: impl Future<Output = std::result::Result<T, tokio_postgres::Error>>) -> Result<T> {
        let mut asked = std::pin::pin!(asked);
        let mut strikes = 0;
        loop {
            match tokio::time::timeout(self.reach.limits.silent, asked.as_mut()).await {
                Ok(answer) => return Ok(answer?),
                Err(_) => strikes = self.judged(strikes).await?,
            }
            if strikes >= STRIKES {
                let last = tokio::time::timeout(Duration::ZERO, asked.as_mut()).await;
                return last.map_or_else(|_| Err(silent()), |answer| Ok(answer?));
            }
        }
    }

    async fn judged(&self, strikes: u32) -> Result<u32> {
        Ok(match self.reach.doing(self.backend.as_ref()).await {
            Found::Working => 0,
            Found::Doubtful => strikes + 1,
            Found::Gone => STRIKES,
        })
    }

    fn settled<T>(lost: &mut bool, serving: &AbortHandle, answer: Result<T>) -> Result<T> {
        if matches!(answer, Err(Error::Setup(_))) {
            *lost = true;
            serving.abort();
        }
        answer
    }

    pub fn execute(&mut self, sql: &str, params: Params<'_>) -> Result<u64> {
        let answer = runtime()?.block_on(async {
            self.known().await?;
            self.heard(self.client.execute(sql, params)).await
        });
        Self::settled(&mut self.lost, &self.serving, answer)
    }

    pub fn batch(&mut self, sql: &str) -> Result<()> {
        let answer = runtime()?.block_on(async {
            self.known().await?;
            self.heard(self.client.batch_execute(sql)).await
        });
        Self::settled(&mut self.lost, &self.serving, answer)
    }

    pub fn query(&mut self, sql: &str, params: Params<'_>) -> Result<Vec<Row>> {
        let answer = runtime()?.block_on(async {
            self.known().await?;
            let given = params.iter().map(|param| *param as &dyn ToSql);
            let mut rows = std::pin::pin!(self.heard(self.client.query_raw(sql, given)).await?);
            let mut all = Vec::new();
            while let Some(row) = self.heard(rows.as_mut().try_next()).await? {
                all.push(row);
            }
            Ok(all)
        });
        Self::settled(&mut self.lost, &self.serving, answer)
    }

    pub fn alive(&mut self) -> bool {
        let Ok(runtime) = runtime() else { return false };
        let within = self.reach.limits.connect;
        let asked = runtime.block_on(async { tokio::time::timeout(within, self.client.batch_execute("SELECT 1")).await });
        let alive = matches!(asked, Ok(Ok(())));
        if !alive {
            self.lost = true;
            self.serving.abort();
        }
        alive
    }

    pub fn notes(&mut self, within: Duration) -> Result<Vec<Note>> {
        let mut told = Vec::new();
        let first = runtime()?.block_on(async { tokio::time::timeout(within, self.notes.recv()).await });
        match first {
            Ok(Some(note)) => told.push(note),
            Ok(None) => return Err(Error::Setup("the listening connection closed".to_owned())),
            Err(_) => return Ok(told),
        }
        while let Ok(note) = self.notes.try_recv() {
            told.push(note);
        }
        Ok(told)
    }
}
