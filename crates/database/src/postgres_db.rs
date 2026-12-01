use std::sync::Arc;
use std::time::Duration;

use bytes::BytesMut;
use postgres::types::{IsNull, ToSql, Type, to_sql_checked};
use postgres::{Client, GenericClient, NoTls};
use rustls_pki_types::CertificateDer;
use rustls_pki_types::pem::PemObject;

use crate::listen::{Ears, Hear, Listener};
use crate::pool::Pool;
use crate::sql::for_postgres;
use crate::{Conn, Dialect, Error, Result, Row, Target, Value};

type Boxed = Box<dyn std::error::Error + Sync + Send>;

pub type Password = Arc<dyn Fn() -> std::result::Result<String, String> + Send + Sync>;

pub const CONNECTIONS: usize = 8;

const SESSION: &str = "-c lock_timeout=30s -c idle_in_transaction_session_timeout=120s";
const WRITING: i32 = 0x7772_6974;

pub struct Postgres {
    target: Target,
    password: Option<Password>,
    pool: Pool,
    scope: String,
    ears: Arc<Ears>,
}

impl Drop for Postgres {
    fn drop(&mut self) {
        let clients = self.pool.drain();
        if !clients.is_empty() {
            std::thread::scope(|scope| {
                let _ = scope.spawn(move || drop(clients)).join();
            });
        }
    }
}

impl std::fmt::Debug for Postgres {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Postgres").finish_non_exhaustive()
    }
}

pub(crate) fn opened(target: &Target, password: Option<&Password>) -> Result<Client> {
    let mut config: postgres::Config = target.url.parse()?;
    if let Some(password) = password {
        config.password(password().map_err(Error::Setup)?);
    }
    config.keepalives_idle(Duration::from_secs(30));
    let given = config.get_options().unwrap_or_default().to_owned();
    config.options(format!("{SESSION} {given}").trim());
    connected(&config, target)
}

fn connected(config: &postgres::Config, target: &Target) -> Result<Client> {
    if target.ca_file.trim().is_empty() {
        return Ok(config.connect(NoTls)?);
    }
    let mut roots = rustls::RootCertStore::empty();
    let certificates = CertificateDer::pem_file_iter(target.ca_file.trim())
        .map_err(|error| Error::Setup(format!("{}: {error}", target.ca_file)))?;
    for certificate in certificates {
        let certificate = certificate.map_err(|error| Error::Setup(format!("{}: {error}", target.ca_file)))?;
        roots.add(certificate).map_err(|error| Error::Setup(error.to_string()))?;
    }
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|error| Error::Setup(error.to_string()))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(config.connect(tokio_postgres_rustls::MakeRustlsConnect::new(tls))?)
}

impl Postgres {
    pub fn connect(target: &Target, password: Option<Password>) -> Result<Self> {
        let pool = Pool::new(CONNECTIONS);
        let made = Self { target: target.clone(), password, pool, scope: String::new(), ears: Arc::default() };
        let first = std::thread::scope(|scope| {
            let open = || -> Result<()> {
                let mut slot = made.pool.take()?;
                slot.ready(|| opened(&made.target, made.password.as_ref()))?;
                slot.keep();
                Ok(())
            };
            scope.spawn(open).join()
        });
        first.map_err(|_| Error::Setup("the database connection thread stopped".to_owned()))??;
        Ok(made)
    }

    pub fn scoped(mut self, scope: &str, connections: usize) -> Self {
        self.scope = scope.to_owned();
        self.pool.limit(connections);
        self
    }

    pub fn listen(&self, channel: &str, hear: Hear) -> Result<Listener> {
        let reach = Reach { target: self.target.clone(), password: self.password.clone() };
        crate::listen::listen(&self.ears, reach, channel, hear)
    }

    pub fn hearing_with(mut self, other: &Postgres) -> Self {
        self.ears = Arc::clone(&other.ears);
        self
    }

    pub fn most(&self) -> usize {
        self.pool.most()
    }

    pub fn listening(&self) -> usize {
        self.ears.connections()
    }

    pub fn run<R: Send>(&self, work: Work, body: impl FnOnce(&mut dyn Conn) -> Result<R> + Send) -> Result<R> {
        let answer = std::thread::scope(|scope| scope.spawn(move || self.ran(work, body)).join());
        answer.map_err(|_| Error::Setup("the database thread stopped".to_owned()))?
    }

    fn ran<R>(&self, work: Work, body: impl FnOnce(&mut dyn Conn) -> Result<R>) -> Result<R> {
        let mut slot = self.pool.take()?;
        let client = slot.ready(|| opened(&self.target, self.password.as_ref()))?;
        let answer = match work {
            Work::Read => body(&mut Pg(client)),
            Work::Write | Work::Transact => transacted(client, work == Work::Write, &self.scope, body),
        };
        let usable = match &answer {
            Ok(_) => true,
            Err(_) => client.batch_execute("ROLLBACK").is_ok(),
        };
        if usable {
            slot.keep();
        }
        answer
    }
}

fn transacted<R>(
    client: &mut Client,
    alone: bool,
    scope: &str,
    body: impl FnOnce(&mut dyn Conn) -> Result<R>,
) -> Result<R> {
    let mut transaction = client.transaction()?;
    if alone {
        let key = format!("SELECT pg_advisory_xact_lock({WRITING}, hashtext(current_schema() || ':' || $1))");
        transaction.execute(key.as_str(), &[&scope])?;
    }
    let done = body(&mut Pg(&mut transaction))?;
    transaction.commit()?;
    Ok(done)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Work {
    Read,
    Write,
    Transact,
}

#[derive(Clone)]
pub struct Reach {
    target: Target,
    password: Option<Password>,
}

impl Reach {
    pub fn open(&self) -> Result<Client> {
        opened(&self.target, self.password.as_ref())
    }
}

struct Pg<'a, C: GenericClient>(&'a mut C);

struct Bound<'a>(&'a Value);

impl std::fmt::Debug for Bound<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl ToSql for Bound<'_> {
    fn to_sql(&self, ty: &Type, out: &mut BytesMut) -> std::result::Result<IsNull, Boxed> {
        match self.0 {
            Value::Null => Ok(IsNull::Yes),
            Value::Integer(number) => integer(*number, ty, out),
            Value::Real(number) => match *ty {
                Type::FLOAT4 => (*number as f32).to_sql(ty, out),
                _ => number.to_sql(ty, out),
            },
            Value::Text(text) => text.as_str().to_sql(ty, out),
            Value::Blob(bytes) => match *ty {
                Type::TEXT | Type::VARCHAR => std::str::from_utf8(bytes)?.to_sql(ty, out),
                _ => bytes.as_slice().to_sql(ty, out),
            },
        }
    }

    fn accepts(_: &Type) -> bool {
        true
    }

    to_sql_checked!();
}

fn integer(number: i64, ty: &Type, out: &mut BytesMut) -> std::result::Result<IsNull, Boxed> {
    match *ty {
        Type::INT2 => i16::try_from(number)?.to_sql(ty, out),
        Type::INT4 => i32::try_from(number)?.to_sql(ty, out),
        Type::BOOL => (number != 0).to_sql(ty, out),
        Type::FLOAT8 => (number as f64).to_sql(ty, out),
        Type::FLOAT4 => (number as f32).to_sql(ty, out),
        Type::TEXT | Type::VARCHAR => number.to_string().as_str().to_sql(ty, out),
        _ => number.to_sql(ty, out),
    }
}

fn column(row: &postgres::Row, index: usize) -> Result<Value> {
    let ty = row.columns().get(index).map(|column| column.type_().clone()).unwrap_or(Type::TEXT);
    let value = match ty {
        Type::INT8 => row.try_get::<_, Option<i64>>(index)?.map(Value::Integer),
        Type::INT4 => row.try_get::<_, Option<i32>>(index)?.map(|number| Value::Integer(i64::from(number))),
        Type::INT2 => row.try_get::<_, Option<i16>>(index)?.map(|number| Value::Integer(i64::from(number))),
        Type::BOOL => row.try_get::<_, Option<bool>>(index)?.map(|flag| Value::Integer(i64::from(flag))),
        Type::FLOAT8 => row.try_get::<_, Option<f64>>(index)?.map(Value::Real),
        Type::FLOAT4 => row.try_get::<_, Option<f32>>(index)?.map(|number| Value::Real(f64::from(number))),
        Type::BYTEA => row.try_get::<_, Option<Vec<u8>>>(index)?.map(Value::Blob),
        Type::NUMERIC => return Err(Error::decode("a NUMERIC column needs a cast to BIGINT or DOUBLE PRECISION")),
        _ => row.try_get::<_, Option<String>>(index)?.map(Value::Text),
    };
    Ok(value.unwrap_or(Value::Null))
}

impl<C: GenericClient> Conn for Pg<'_, C> {
    fn dialect(&self) -> Dialect {
        Dialect::Postgres
    }

    fn execute(&mut self, sql: &str, args: &[Value]) -> Result<u64> {
        let bound: Vec<Bound<'_>> = args.iter().map(Bound).collect();
        let refs: Vec<&(dyn ToSql + Sync)> = bound.iter().map(|value| value as &(dyn ToSql + Sync)).collect();
        Ok(self.0.execute(for_postgres(sql).as_str(), &refs)?)
    }

    fn query(&mut self, sql: &str, args: &[Value]) -> Result<Vec<Row>> {
        let bound: Vec<Bound<'_>> = args.iter().map(Bound).collect();
        let refs: Vec<&(dyn ToSql + Sync)> = bound.iter().map(|value| value as &(dyn ToSql + Sync)).collect();
        let rows = self.0.query(for_postgres(sql).as_str(), &refs)?;
        rows.iter()
            .map(|row| (0..row.len()).map(|index| column(row, index)).collect::<Result<Vec<Value>>>().map(Row))
            .collect()
    }

    fn batch(&mut self, sql: &str) -> Result<()> {
        Ok(self.0.batch_execute(sql)?)
    }
}
