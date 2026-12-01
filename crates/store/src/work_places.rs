use std::collections::BTreeMap;

use database::{Claim, Conn, Row, args};
use serde::{Deserialize, Serialize};
use serde_json::Value;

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
    pub branch: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Way {
    Last,
    Fresh,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    pub said: String,
    pub way: Way,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LostWork {
    pub since: Option<i64>,
    pub at: i64,
    pub why: String,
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
    pub open: bool,
    pub saved_at: Option<i64>,
    pub lost: Option<LostWork>,
    pub offered: Option<Offer>,
    pub accepted: Option<Way>,
    #[serde(flatten)]
    pub newer: BTreeMap<String, Value>,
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
    pub lost: Option<&'a LostWork>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RepositorySource {
    pub owner: String,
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
            let known = found(conn, opening.place)?;
            let moved = known.as_ref().is_some_and(|known| known.disk != opening.disk) || opening.lost.is_some();
            let mut work = known.map(|known| known.work).unwrap_or_default();
            if moved {
                (work.unsaved, work.lasting) = (None, false);
            }
            if let Some(lost) = opening.lost {
                let since = work.lost.as_ref().map_or(lost.since, |earlier| earlier.since);
                work.lost = Some(LostWork { since, ..lost.clone() });
            }
            (work.open, work.offered, work.accepted) = (true, None, None);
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
                lost: known.work.lost,
                open: known.work.open,
                newer: known.work.newer,
                saved_at: Some(now()),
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

    pub fn close_work_place(&self, claim: &Claim, opened: &WorkPlace) -> Result<()> {
        self.write(|conn| {
            standing(conn, claim)?;
            if found(conn, &opened.place)?.is_some_and(|known| known.epoch == opened.epoch && known.work.open) {
                changed(conn, &opened.place, |work| work.open = false)?;
            }
            Ok(())
        })
    }

    pub fn offer_work(&self, claim: &Claim, place: &str, offer: &Offer) -> Result<()> {
        self.write(|conn| {
            standing(conn, claim)?;
            changed(conn, place, |work| work.offered = Some(offer.clone()))
        })
    }

    pub fn accept_work(&self, place: &str, said: &str) -> Result<()> {
        self.write(|conn| {
            changed(conn, place, |work| {
                if let Some(offer) = work.offered.take_if(|offer| offer.said == said) {
                    work.accepted = Some(offer.way);
                }
            })
        })
    }

    pub fn offered_work(&self, said: &str) -> Result<Vec<WorkPlace>> {
        let offers = |row: &WorkPlace| row.work.offered.as_ref().is_some_and(|offer| offer.said == said);
        Ok(self.work_places()?.into_iter().filter(offers).collect())
    }

    pub fn told_lost(&self, place: &str, lost: &LostWork) -> Result<()> {
        self.write(|conn| {
            changed(conn, place, |work| {
                work.lost.take_if(|known| known == lost);
            })
        })
    }

    pub fn keep_place_repository(&self, place: &str, repository: &KeptRepository) -> Result<()> {
        self.write(|conn| {
            changed(conn, place, |work| {
                if work.repository.is_none() {
                    work.repository = Some(repository.clone());
                }
            })
        })
    }

    pub fn ask_reset(&self, place: &str, commit: &str) -> Result<()> {
        self.write(|conn| changed(conn, place, |work| work.reset = Some(commit.to_owned())))
    }

    pub fn reset_done(&self, place: &str, commit: &str) -> Result<()> {
        self.write(|conn| {
            changed(conn, place, |work| {
                work.reset.take_if(|asked| asked == commit);
            })
        })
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

    pub fn repository_source(&self, owner: &str, id: &str) -> Result<Option<RepositorySource>> {
        self.read(|conn| {
            let sql = "SELECT remote, resources FROM sources_by_owner WHERE owner = ?1 AND id = ?2";
            let source = conn.row(sql, args![owner, id])?.map(|row| {
                let resources: i64 = row.get(1)?;
                Ok::<_, database::Error>(RepositorySource {
                    owner: owner.to_owned(),
                    id: id.to_owned(),
                    remote: row.get(0)?,
                    resources: resources != 0,
                })
            });
            Ok(source.transpose()?)
        })
    }

    pub fn keep_repository_source(&self, source: &RepositorySource) -> Result<()> {
        if self.repository_source(&source.owner, &source.id)?.as_ref() == Some(source) {
            return Ok(());
        }
        self.write(|conn| {
            conn.execute(
                "INSERT INTO sources_by_owner (owner, id, remote, resources) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (owner, id) DO UPDATE SET remote = excluded.remote, resources = excluded.resources",
                args![source.owner, source.id, source.remote, i64::from(source.resources)],
            )?;
            Ok(())
        })
    }
}

const OLD_SOURCES: &str = "SELECT id, remote, resources FROM repository_sources ORDER BY id";
const OWNER_OF: &str = "SELECT owner FROM ownership WHERE kind = ?1 AND id = ?2";

fn owned_sources(conn: &mut dyn Conn) -> database::Result<Vec<RepositorySource>> {
    let old = conn.query(OLD_SOURCES, &[])?;
    if old.is_empty() {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    for data in conn.all::<String>("SELECT data FROM applications ORDER BY id", &[])? {
        let Ok(application) = serde_json::from_str::<crate::Application>(&data) else { continue };
        let recorded: Option<String> = conn.one(OWNER_OF, args![crate::ownership::APPLICATION, application.id])?;
        let owner = recorded.unwrap_or_else(|| domain::principal::LOCAL_USER.to_owned());
        for row in &old {
            let id: String = row.get(0)?;
            if !application.repositories.iter().any(|known| known.id == id) {
                continue;
            }
            let resources: i64 = row.get(2)?;
            let id = crate::settled_id(&id);
            found.push(RepositorySource { owner: owner.clone(), id, remote: row.get(1)?, resources: resources != 0 });
        }
    }
    Ok(found)
}

pub(crate) fn sources_take_their_owner(conn: &mut dyn Conn) -> database::Result<()> {
    for source in owned_sources(conn)? {
        conn.execute(
            "INSERT INTO sources_by_owner (owner, id, remote, resources) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (owner, id) DO NOTHING",
            args![source.owner, source.id, source.remote, i64::from(source.resources)],
        )?;
    }
    conn.execute("DELETE FROM repository_sources", &[])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opening(place: &'static str) -> Opening<'static> {
        Opening { place, owner: "ana", item: "i1", disk: "d1", root: "/one", repository: None, lost: None }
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
        store.ask_reset("p", "c1").expect("asked");
        store.work_unsaved(&claim, "p", Some("too big"), true).expect("told");
        let known = store.work_place("p").expect("read").expect("known");
        assert_eq!((known.work.unsaved.as_deref(), known.work.lasting), (Some("too big"), true));
        let kept = store.keep_work(&claim, &opened, &KeptWork::default()).expect("kept").expect("stands");
        assert_eq!((kept.work.reset.as_deref(), kept.work.unsaved), (Some("c1"), None));
        store.ask_reset("p", "c2").expect("asked again");
        store.reset_done("p", "c1").expect("the first one is done");
        assert_eq!(store.work_place("p").expect("read").expect("known").work.reset.as_deref(), Some("c2"));
        store.reset_done("p", "c2").expect("done");
        assert_eq!(store.work_place("p").expect("read").expect("known").work.reset, None);
        assert!(!store.forget_work_place(&opened).expect("older"));
        let known = store.work_place("p").expect("read").expect("known");
        assert!(store.forget_work_place(&known).expect("forgotten"));
    }

    #[test]
    fn what_a_newer_server_wrote_of_a_place_outlives_the_writes_of_this_one() {
        let store = Store::in_memory(0).expect("store");
        let claim = store.take_claim("place/p", "one", 60_000).expect("claim").expect("taken");
        let opened = store.open_work_place(&claim, &opening("p")).expect("opened");
        let set = "UPDATE work_places SET data = ?1";
        let newer = serde_json::json!({ "object": "k0", "brand_new": { "kept": true } }).to_string();
        store.write(|conn| Ok(conn.execute(set, args![newer]).map(drop)?)).expect("newer");
        store.ask_reset("p", "c1").expect("asked");
        let kept = store.keep_work(&claim, &opened, &KeptWork::default()).expect("kept").expect("stands");
        let again = store.open_work_place(&claim, &opening("p")).expect("opened");
        for work in [kept.work, again.work] {
            assert_eq!(work.newer.get("brand_new"), Some(&serde_json::json!({ "kept": true })));
        }
    }

    #[test]
    fn what_was_lost_is_kept_until_it_is_told_and_a_way_on_is_taken_only_by_who_read_it() {
        let store = Store::in_memory(0).expect("store");
        let claim = store.take_claim("place/p", "one", 60_000).expect("claim").expect("taken");
        let before = store.open_work_place(&claim, &opening("p")).expect("opened");
        assert!(before.work.open);
        store.work_unsaved(&claim, "p", Some("down"), false).expect("told");
        store.close_work_place(&claim, &before).expect("closed");
        let said = Offer { said: "go on?".into(), way: Way::Fresh };
        store.offer_work(&claim, "p", &said).expect("offered");
        assert_eq!(store.offered_work("go on?").expect("rows").len(), 1);
        store.accept_work("p", "another question").expect("not this one");
        assert_eq!(store.work_place("p").expect("read").expect("known").work.accepted, None);
        store.accept_work("p", "go on?").expect("accepted");
        let known = store.work_place("p").expect("read").expect("known");
        assert_eq!((known.work.accepted, known.work.offered, known.work.open), (Some(Way::Fresh), None, false));
        let first = LostWork { since: Some(5), at: 9, why: "down".into() };
        let there = Opening { disk: "d2", lost: Some(&first), ..opening("p") };
        let opened = store.open_work_place(&claim, &there).expect("opened");
        assert_eq!((opened.work.unsaved, opened.work.accepted), (None, None));
        let second = LostWork { since: Some(7), at: 12, why: "gone".into() };
        let opened = store.open_work_place(&claim, &Opening { lost: Some(&second), ..there }).expect("again");
        let lost = opened.work.lost.clone().expect("lost");
        assert_eq!((lost.since, lost.why.as_str()), (Some(5), "gone"), "from the oldest save that counts");
        let kept = store.keep_work(&claim, &opened, &KeptWork::default()).expect("kept").expect("stands");
        assert!(kept.work.saved_at.is_some() && kept.work.open && kept.work.lost.as_ref() == Some(&lost));
        store.told_lost("p", &first).expect("another");
        assert!(store.work_place("p").expect("read").expect("known").work.lost.is_some());
        store.told_lost("p", &lost).expect("told");
        assert_eq!(store.work_place("p").expect("read").expect("known").work.lost, None);
    }

    #[test]
    fn the_remote_of_a_repository_belongs_to_its_owner() {
        let store = Store::in_memory(0).expect("store");
        let source =
            RepositorySource { owner: "ana".into(), id: "r1".into(), remote: "https://x/y".into(), resources: true };
        store.keep_repository_source(&source).expect("kept");
        store.keep_repository_source(&source).expect("again");
        assert_eq!(store.repository_source("ana", "r1").expect("read"), Some(source.clone()));
        assert_eq!(store.repository_source("bia", "r1").expect("read"), None);
        let other = RepositorySource { owner: "bia".into(), remote: "https://z".into(), ..source.clone() };
        store.keep_repository_source(&other).expect("other");
        assert_eq!(store.repository_source("ana", "r1").expect("read"), Some(source));
    }

    #[test]
    fn the_sources_kept_before_the_owner_go_to_the_owner_of_their_application() {
        let store = Store::in_memory(0).expect("store");
        let repository = crate::Repository { id: "r1".into(), ..crate::Repository::default() };
        let application = crate::Application {
            id: "a".into(),
            name: "A".into(),
            repositories: vec![repository],
            ..crate::Application::default()
        };
        store.save_application(&application).expect("saved");
        store.set_owner(crate::ownership::APPLICATION, "a", "ana").expect("owner");
        let rows = "INSERT INTO repository_sources (id, remote, resources) VALUES ('r1', 'https://x', 1), ('r9', 'https://y', 0)";
        store.database().write(|conn| conn.batch(rows)).expect("old rows");
        crate::schema::migrate(store.database()).expect("again");
        let found = store.repository_source("ana", "r1").expect("read").expect("carried");
        assert_eq!((found.remote.as_str(), found.resources), ("https://x", true));
        let left: i64 = store
            .database()
            .read(|conn| conn.one("SELECT COUNT(*) FROM repository_sources", &[]))
            .expect("read")
            .expect("count");
        assert_eq!(left, 0);
    }
}
