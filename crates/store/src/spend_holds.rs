use database::{Claim, Conn, args, now_ms};
use domain::quota::Scope;

use crate::spend::{Spent, column, insert};
use crate::{Result, Store, signed};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ceiling<'a> {
    pub scope: Scope,
    pub id: &'a str,
    pub limit_micros: u64,
    pub since: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hold {
    pub scope: Scope,
    pub spent_micros: u64,
    pub others_micros: u64,
    pub granted_micros: u64,
}

const LEAST_MICROS: u64 = 500_000;

const DEAD: &str = "DELETE FROM spend_holds WHERE NOT EXISTS (SELECT 1 FROM claims
     WHERE claims.name = spend_holds.claim AND claims.holder = spend_holds.holder
     AND claims.epoch = spend_holds.epoch AND claims.until >= ?1)";

fn total(conn: &mut dyn Conn, sql: &str, bound: &[database::Value]) -> Result<u64> {
    Ok(conn.one::<i64>(sql, bound)?.unwrap_or(0).max(0).unsigned_abs())
}

fn hold(conn: &mut dyn Conn, hold: &str, ceiling: &Ceiling<'_>, shares: u64) -> Result<Hold> {
    let name = column(ceiling.scope).unwrap_or("agent");
    let spent = total(
        conn,
        &format!("SELECT CAST(COALESCE(SUM(micros), 0) AS BIGINT) FROM spend WHERE at >= ?1 AND {name} = ?2"),
        args![ceiling.since, ceiling.id],
    )?;
    let others = total(
        conn,
        &format!(
            "SELECT CAST(COALESCE(SUM({name}_micros), 0) AS BIGINT) FROM spend_holds WHERE {name} = ?1 AND id <> ?2"
        ),
        args![ceiling.id, hold],
    )?;
    let free = ceiling.limit_micros.saturating_sub(spent).saturating_sub(others);
    let granted = free.div_ceil(shares.max(1)).max(LEAST_MICROS).min(free);
    Ok(Hold { scope: ceiling.scope, spent_micros: spent, others_micros: others, granted_micros: granted })
}

impl Store {
    pub fn hold_spend(
        &self,
        id: &str,
        who: &Spent,
        ceilings: &[Ceiling<'_>],
        (shares, claim): (usize, &Claim),
    ) -> Result<Vec<Hold>> {
        let shares = u64::try_from(shares).unwrap_or(1);
        self.write(|conn| {
            if !claim.stands(conn)? {
                return Err(crate::Error::Lost(claim.name.clone()));
            }
            let now = now_ms(conn)?;
            conn.execute(DEAD, args![now])?;
            let mut holds = Vec::new();
            for ceiling in ceilings.iter().filter(|ceiling| column(ceiling.scope).is_some()) {
                holds.push(hold(conn, id, ceiling, shares)?);
            }
            let of = |scope: Scope| {
                let found = holds.iter().find(|hold| hold.scope == scope);
                signed(found.map_or(0, |hold| hold.granted_micros))
            };
            conn.execute("DELETE FROM spend_holds WHERE id = ?1", args![id])?;
            conn.execute(
                "INSERT INTO spend_holds (id, agent, application, owner, agent_micros, application_micros, owner_micros,
                 claim, holder, epoch) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                args![
                    id,
                    who.agent,
                    who.application,
                    who.owner,
                    of(Scope::Agent)?,
                    of(Scope::Application)?,
                    of(Scope::Person)?,
                    claim.name,
                    claim.holder,
                    claim.epoch
                ],
            )?;
            Ok(holds)
        })
    }

    pub fn release_spend(&self, id: &str) -> Result<()> {
        self.write(|conn| {
            conn.execute("DELETE FROM spend_holds WHERE id = ?1", args![id])?;
            Ok(())
        })
    }

    pub fn record_spend_of(&self, id: &str, spent: &Spent) -> Result<()> {
        if spent.cost == domain::billing::Cost::default() {
            return Ok(());
        }
        let micros = signed(spent.cost.known_micros)?;
        self.write(|conn| {
            insert(conn, spent)?;
            for name in ["agent_micros", "application_micros", "owner_micros"] {
                conn.execute(
                    &format!(
                        "UPDATE spend_holds SET {name} = CASE WHEN {name} > ?2 THEN {name} - ?2 ELSE 0 END WHERE id = ?1"
                    ),
                    args![id, micros],
                )?;
            }
            Ok(())
        })
    }
}
