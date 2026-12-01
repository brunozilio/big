use database::{Claim, Conn, Row, args};
use serde::{Deserialize, Serialize};

use crate::log::now;
use crate::{Error, Result, Store};

const MOST_ROOTS: usize = 16;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeptRepository {
    pub id: String,
    pub owner: String,
    pub place: Option<String>,
    pub remote: Option<String>,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeptWork {
    pub object: Option<String>,
    pub sha256: String,
    pub size: u64,
    pub fingerprint: String,
    pub pristine: bool,
    pub repository: Option<KeptRepository>,
    pub excluded: Vec<String>,
    pub unsaved: Option<String>,
    pub lasting: bool,
    pub reset: Option<String>,
    pub roots: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkPlace {
    pub place: String,
    pub owner: String,
    pub item: String,
    pub number: i64,
    pub epoch: i64,
    pub disk: String,
    pub at: i64,
    pub work: KeptWork,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opening<'a> {
    pub place: &'a str,
    pub owner: &'a str,
    pub item: &'a str,
    pub disk: &'a str,
    pub root: &'a str,
    pub repository: Option<&'a KeptRepository>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RepositorySource {
    pub id: String,
    pub remote: String,
    pub resources: bool,
}

const COLUMNS: &str = "place, owner, item, number, epoch, disk, at, data";

fn read(row: &Row) -> database::Result<WorkPlace> {
    let data: String = row.get(7)?;
    let work = serde_json::from_str(&data).map_err(|error| database::Error::decode(error.to_string()))?;
    Ok(WorkPlace {
        place: row.get(0)?,
        owner: row.get(1)?,
        item: row.get(2)?,
        number: row.get(3)?,
        epoch: row.get(4)?,
        disk: row.get(5)?,
        at: row.get(6)?,
        work,
    })
}

fn found(conn: &mut dyn Conn, place: &str) -> database::Result<Option<WorkPlace>> {
    let sql = format!("SELECT {COLUMNS} FROM work_places WHERE place = ?1");
    conn.row(&sql, args![place])?.as_ref().map(read).transpose()
}

fn text(work: &KeptWork) -> database::Result<String> {
    serde_json::to_string(work).map_err(|error| database::Error::decode(error.to_string()))
}

fn standing(conn: &mut dyn Conn, claim: &Claim) -> Result<()> {
    if claim.stands(conn)? { Ok(()) } else { Err(Error::Lost(claim.name.clone())) }
}

fn changed(conn: &mut dyn Conn, place: &str, change: impl FnOnce(&mut KeptWork)) -> Result<()> {
    if let Some(mut known) = found(conn, place)? {
        change(&mut known.work);
        conn.execute("UPDATE work_places SET data = ?2 WHERE place = ?1", args![place, text(&known.work)?])?;
    }
    Ok(())
}

impl Store {
    pub fn work_place(&self, place: &str) -> Result<Option<WorkPlace>> {
        self.read(|conn| Ok(found(conn, place)?))
    }

    pub fn work_places(&self) -> Result<Vec<WorkPlace>> {
        self.read(|conn| {
            let rows = conn.query(&format!("SELECT {COLUMNS} FROM work_places ORDER BY place"), &[])?;
            Ok(rows.iter().map(read).collect::<database::Result<_>>()?)
        })
    }

    pub fn work_places_of(&self, item: &str) -> Result<Vec<WorkPlace>> {
        self.read(|conn| {
            let sql = format!("SELECT {COLUMNS} FROM work_places WHERE item = ?1 ORDER BY place");
            let rows = conn.query(&sql, args![item])?;
            Ok(rows.iter().map(read).collect::<database::Result<_>>()?)
        })
    }

    pub fn open_work_place(&self, claim: &Claim, opening: &Opening<'_>) -> Result<WorkPlace> {
        self.write(|conn| {
            standing(conn, claim)?;
            let mut work = found(conn, opening.place)?.map(|known| known.work).unwrap_or_default();
            if let Some(repository) = opening.repository {
                work.repository = Some(repository.clone());
            }
            if !work.roots.iter().any(|root| root == opening.root) {
                work.roots.push(opening.root.to_owned());
                let extra = work.roots.len().saturating_sub(MOST_ROOTS);
                work.roots.drain(..extra);
            }
            conn.execute(
                "INSERT INTO work_places (place, owner, item, number, epoch, disk, at, data)
                 VALUES (?1, ?2, ?3, 0, ?4, ?5, ?6, ?7)
                 ON CONFLICT (place) DO UPDATE SET owner = excluded.owner, item = excluded.item,
                 epoch = excluded.epoch, disk = excluded.disk, at = excluded.at, data = excluded.data",
                args![opening.place, opening.owner, opening.item, claim.epoch, opening.disk, now(), text(&work)?],
            )?;
            let kept = found(conn, opening.place)?;
            Ok(kept.ok_or_else(|| database::Error::decode("the place just written is missing"))?)
        })
    }

    pub fn keep_work(&self, claim: &Claim, opened: &WorkPlace, work: &KeptWork) -> Result<Option<WorkPlace>> {
        self.write(|conn| {
            standing(conn, claim)?;
            let Some(known) = found(conn, &opened.place)? else { return Ok(None) };
            if known.epoch != opened.epoch || known.number != opened.number {
                return Ok(None);
            }
            let kept = KeptWork {
                reset: known.work.reset,
                roots: known.work.roots,
                repository: known.work.repository,
                ..work.clone()
            };
            conn.execute(
                "UPDATE work_places SET number = number + 1, at = ?2, data = ?3 WHERE place = ?1",
                args![opened.place, now(), text(&kept)?],
            )?;
            Ok(found(conn, &opened.place)?)
        })
    }

    pub fn work_unsaved(&self, claim: &Claim, place: &str, why: Option<&str>, lasting: bool) -> Result<()> {
        self.write(|conn| {
            standing(conn, claim)?;
            changed(conn, place, |work| {
                work.unsaved = why.map(str::to_owned);
                work.lasting = lasting && why.is_some();
            })
        })
    }

    pub fn ask_reset(&self, place: &str, commit: Option<&str>) -> Result<()> {
        self.write(|conn| changed(conn, place, |work| work.reset = commit.map(str::to_owned)))
    }

    pub fn forget_work_place(&self, known: &WorkPlace) -> Result<bool> {
        self.write(|conn| {
            let gone = conn.execute(
                "DELETE FROM work_places WHERE place = ?1 AND number = ?2 AND epoch = ?3",
                args![known.place, known.number, known.epoch],
            )?;
            Ok(gone > 0)
        })
    }

    pub fn repository_source(&self, id: &str) -> Result<Option<RepositorySource>> {
        self.read(|conn| {
            let row = conn.row("SELECT id, remote, resources FROM repository_sources WHERE id = ?1", args![id])?;
            let source = row.map(|row| {
                let resources: i64 = row.get(2)?;
                Ok::<_, database::Error>(RepositorySource {
                    id: row.get(0)?,
                    remote: row.get(1)?,
                    resources: resources != 0,
                })
            });
            Ok(source.transpose()?)
        })
    }

    pub fn keep_repository_source(&self, source: &RepositorySource) -> Result<()> {
        if self.repository_source(&source.id)?.as_ref() == Some(source) {
            return Ok(());
        }
        self.write(|conn| {
            conn.execute(
                "INSERT INTO repository_sources (id, remote, resources) VALUES (?1, ?2, ?3)
                 ON CONFLICT (id) DO UPDATE SET remote = excluded.remote, resources = excluded.resources",
                args![source.id, source.remote, i64::from(source.resources)],
            )?;
            Ok(())
        })
    }

    pub fn git_token_for(&self, owner: &str, connection: &str) -> Result<Option<String>> {
        self.read(|conn| {
            let sql = "SELECT MIN(token) FROM git_tokens WHERE owner = ?1 AND connection = ?2";
            Ok(conn.one::<Option<String>>(sql, args![owner, connection])?.flatten())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opening(place: &'static str) -> Opening<'static> {
        Opening { place, owner: "ana", item: "i1", disk: "d1", root: "/one", repository: None }
    }

    #[test]
    fn only_the_server_that_opened_a_place_last_keeps_work_in_it() {
        let store = Store::in_memory(0).expect("store");
        let one = store.take_claim("place/p", "one", 60_000).expect("claim").expect("taken");
        let opened = store.open_work_place(&one, &opening("p")).expect("opened");
        assert_eq!((opened.number, opened.epoch), (0, one.epoch));
        let work = KeptWork { object: Some("k1".into()), ..KeptWork::default() };
        let kept = store.keep_work(&one, &opened, &work).expect("kept").expect("stands");
        assert_eq!(kept.number, 1);
        assert_eq!(store.keep_work(&one, &opened, &work).expect("again"), None, "it was kept from an older one");
        store.release_claim(&one).expect("released");
        let two = store.take_claim("place/p", "two", 60_000).expect("claim").expect("taken");
        assert!(matches!(store.keep_work(&one, &kept, &work), Err(Error::Lost(_))), "its claim is another's");
        let there = Opening { disk: "d2", root: "/two", ..opening("p") };
        let opened = store.open_work_place(&two, &there).expect("opened");
        assert_eq!(opened.number, 1);
        assert_eq!(opened.work.roots, ["/one", "/two"]);
        assert_eq!(opened.work.object.as_deref(), Some("k1"));
        store.release_claim(&two).expect("released");
        let again = store.take_claim("place/p", "one", 60_000).expect("claim").expect("taken");
        assert_eq!(store.keep_work(&again, &kept, &work).expect("late"), None, "another server opened it in between");
    }

    #[test]
    fn a_reset_asked_by_another_server_outlives_the_saves_and_the_reason_of_an_unsaved_place_does_not() {
        let store = Store::in_memory(0).expect("store");
        let claim = store.take_claim("place/p", "one", 60_000).expect("claim").expect("taken");
        let opened = store.open_work_place(&claim, &opening("p")).expect("opened");
        store.ask_reset("p", Some("c1")).expect("asked");
        store.work_unsaved(&claim, "p", Some("too big"), true).expect("told");
        let known = store.work_place("p").expect("read").expect("known");
        assert_eq!((known.work.unsaved.as_deref(), known.work.lasting), (Some("too big"), true));
        let kept = store.keep_work(&claim, &opened, &KeptWork::default()).expect("kept").expect("stands");
        assert_eq!((kept.work.reset.as_deref(), kept.work.unsaved), (Some("c1"), None));
        store.ask_reset("p", None).expect("done");
        assert_eq!(store.work_place("p").expect("read").expect("known").work.reset, None);
        assert!(!store.forget_work_place(&opened).expect("older"));
        let known = store.work_place("p").expect("read").expect("known");
        assert!(store.forget_work_place(&known).expect("forgotten"));
    }

    #[test]
    fn the_remote_of_a_repository_is_known_by_its_id() {
        let store = Store::in_memory(0).expect("store");
        let source = RepositorySource { id: "r1".into(), remote: "https://x/y".into(), resources: true };
        store.keep_repository_source(&source).expect("kept");
        store.keep_repository_source(&source).expect("again");
        assert_eq!(store.repository_source("r1").expect("read"), Some(source));
        assert_eq!(store.repository_source("r2").expect("read"), None);
        store.put_git_token("t", "ana", "c1").expect("token");
        assert_eq!(store.git_token_for("ana", "c1").expect("read").as_deref(), Some("t"));
        assert_eq!(store.git_token_for("ana", "c2").expect("read"), None);
    }
}
