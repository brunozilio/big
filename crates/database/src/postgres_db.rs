use std::sync::Arc;

use bytes::BytesMut;
use tokio_postgres::types::{IsNull, ToSql, Type, to_sql_checked};

use crate::limits::Limits;
use crate::listen::{Ears, Hear, Listener};
use crate::pool::Pool;
use crate::sql::for_postgres;
use crate::wire::{Reach, Wire};
use crate::{Conn, Dialect, Error, Result, Row, Target, Value};

type Boxed = Box<dyn std::error::Error + Sync + Send>;

pub type Password = Arc<dyn Fn() -> std::result::Result<String, String> + Send + Sync>;

pub const CONNECTIONS: usize = 8;

const WRITING: i32 = 0x7772_6974;

pub struct Postgres {
    reach: Reach,
    pool: Pool,
    scope: String,
    ears: Arc<Ears>,
}

impl std::fmt::Debug for Postgres {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Postgres").finish_non_exhaustive()
    }
}

impl Postgres {
    pub fn connect(target: &Target, password: Option<Password>, limits: Limits) -> Result<Self> {
        let pool = Pool::new(CONNECTIONS, limits.wait, limits.idle_check);
        let reach = Reach::new(target, password, limits);
        let made = Self { reach, pool, scope: String::new(), ears: Arc::default() };
        let first = std::thread::scope(|scope| {
            let open = || -> Result<()> {
                let mut slot = made.pool.take()?;
                slot.ready(|| made.reach.open())?;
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
        crate::listen::listen(&self.ears, self.reach.clone(), channel, hear)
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
        let wire = slot.ready(|| self.reach.open())?;
        let answer = match work {
            Work::Read => body(&mut Pg(wire)),
            Work::Write | Work::Transact => self.transacted(wire, work == Work::Write, body),
        };
        let usable = match &answer {
            Ok(_) => true,
            Err(_) => !wire.is_closed() && wire.batch("ROLLBACK").is_ok(),
        };
        if usable {
            slot.keep();
        } else {
            let lost = wire.is_lost();
            drop(slot);
            if lost {
                self.pool.discard_idle();
            }
        }
        answer
    }

    fn transacted<R>(
        &self,
        wire: &mut Wire,
        alone: bool,
        body: impl FnOnce(&mut dyn Conn) -> Result<R>,
    ) -> Result<R> {
        let write = self.reach.limits.write.as_millis();
        wire.batch(&format!("BEGIN; SET LOCAL statement_timeout = {write}"))?;
        if alone {
            let key = format!("SELECT pg_advisory_xact_lock({WRITING}, hashtext(current_schema() || ':' || $1))");
            wire.execute(&key, &[&self.scope])?;
        }
        let done = body(&mut Pg(wire))?;
        wire.batch("COMMIT")?;
        Ok(done)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Work {
    Read,
    Write,
    Transact,
}

struct Pg<'a>(&'a mut Wire);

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

fn column(row: &tokio_postgres::Row, index: usize) -> Result<Value> {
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

impl Conn for Pg<'_> {
    fn dialect(&self) -> Dialect {
        Dialect::Postgres
    }

    fn execute(&mut self, sql: &str, args: &[Value]) -> Result<u64> {
        let bound: Vec<Bound<'_>> = args.iter().map(Bound).collect();
        let refs: Vec<&(dyn ToSql + Sync)> = bound.iter().map(|value| value as &(dyn ToSql + Sync)).collect();
        self.0.execute(for_postgres(sql).as_str(), &refs)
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
        self.0.batch(sql)
    }
}
