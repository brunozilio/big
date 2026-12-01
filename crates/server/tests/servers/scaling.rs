use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use domain::workflow::ItemId;
use serde_json::{Value, json};

use crate::place::{Asked, Place, Server, until};

const CAPACITY: usize = 3;
const TARGET: f64 = 2.0;
const MOST: usize = 4;
const LOOKED_EVERY: Duration = Duration::from_secs(2);
const OUT_COOLDOWN: Duration = Duration::from_secs(2);
const IN_COOLDOWN: Duration = Duration::from_secs(6);
const WITHIN: Duration = Duration::from_secs(240);

const BUSY: &str = r#"import { workflow, step } from "sdk";
const only = step({ name: "only", async run(ctx) {
  const { n, log, seconds } = ctx.item.input;
  await ctx.exec(`printf "${n} " >> ${log}; sleep ${seconds}`, { retry: { max: 5 } });
  return ctx.pass({ n });
} });
export default workflow({ name: "busy", steps: [only()] });
"#;

fn told(folder: &Path) -> BTreeMap<String, Value> {
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let lines = files.filter(|file| file.path().extension().is_some_and(|extension| extension == "json"));
    let fresh = lines.filter(|file| {
        let age = file.metadata().ok().and_then(|meta| meta.modified().ok()).and_then(|at| at.elapsed().ok());
        age.is_some_and(|age| age < Duration::from_secs(3))
    });
    let read = fresh.filter_map(|file| serde_json::from_str::<Value>(&std::fs::read_to_string(file.path()).ok()?).ok());
    read.map(|line| (line["node"].as_str().unwrap_or_default().to_owned(), line)).collect()
}

struct Tracking {
    servers: Vec<Server>,
    gone: Vec<Server>,
    out_at: Option<Instant>,
    in_at: Option<Instant>,
    most: usize,
    spread: BTreeMap<String, u64>,
    began: Instant,
}

impl Tracking {
    fn wanted(&self, average: f64) -> usize {
        let now = u32::try_from(self.servers.len()).expect("few");
        let wanted = (1..=u32::try_from(MOST).expect("few")).find(|count| f64::from(now) * average <= TARGET * f64::from(*count));
        wanted.map_or(MOST, |count| usize::try_from(count).expect("few"))
    }

    async fn follow(&mut self, place: &Place, folder: &Path) {
        let lines = told(folder);
        for (node, line) in &lines {
            let most = self.spread.entry(node.clone()).or_default();
            *most = (*most).max(line["items"].as_u64().unwrap_or(0));
        }
        let known: Vec<&Value> = self.servers.iter().filter_map(|server| lines.get(server.node())).collect();
        if known.is_empty() {
            return;
        }
        let loads: Vec<f64> = known.iter().filter_map(|line| line["load"].as_f64()).collect();
        let average = loads.iter().sum::<f64>() / f64::from(u32::try_from(loads.len()).expect("few"));
        let wanted = self.wanted(average);
        let waiting = known[0]["waiting"].as_u64().unwrap_or(0);
        let seconds = self.began.elapsed().as_secs();
        eprintln!("t={seconds:>3}s servers={} loads={loads:?} average={average:.2} waiting={waiting} wanted={wanted}", self.servers.len());
        let now = Instant::now();
        let rested = |at: Option<Instant>, cooldown| at.is_none_or(|at| now.duration_since(at) >= cooldown);
        if wanted > self.servers.len() && rested(self.out_at, OUT_COOLDOWN) {
            while self.servers.len() < wanted {
                self.servers.push(started(place).await);
            }
            (self.out_at, self.in_at) = (Some(now), Some(now));
        } else if wanted < self.servers.len() && average < TARGET * 0.9 && rested(self.in_at, IN_COOLDOWN) {
            let mut leaves = self.servers.remove(0);
            leaves.ask_to_stop();
            self.gone.push(leaves);
            self.in_at = Some(now);
        }
        self.most = self.most.max(self.servers.len());
    }

    async fn until(&mut self, place: &Place, folder: &Path, what: &str, done: impl Fn(&Tracking) -> bool) {
        let give_up = Instant::now() + WITHIN;
        while !done(self) {
            assert!(Instant::now() < give_up, "never: {what}");
            self.follow(place, folder).await;
            tokio::time::sleep(LOOKED_EVERY).await;
        }
    }

    fn ended(&self, ids: &[String]) -> usize {
        let store = &self.servers[0].store;
        ids.iter().filter(|id| store.item(&ItemId::from(id.as_str())).ok().flatten().is_some_and(|item| item.is_finished())).count()
    }
}

async fn started(place: &Place) -> Server {
    Server::start(place, Asked { capacity: CAPACITY, workflows: vec![("busy.ts", BUSY)], ..Asked::default() }).await
}

fn made(server: &Server, log: &Path, (from, count, seconds): (usize, usize, u32)) -> Vec<String> {
    (from..from + count)
        .map(|n| server.run("busy", json!({ "title": "t", "n": n, "log": log, "seconds": seconds, "creator": "local", "owner": "local" })))
        .collect()
}

fn ran(log: &Path) -> BTreeMap<String, usize> {
    let text = std::fs::read_to_string(log).unwrap_or_default();
    text.split_whitespace().fold(BTreeMap::new(), |mut all, n| {
        *all.entry(n.to_owned()).or_default() += 1;
        all
    })
}

fn measured() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("folder");
    let folder = dir.path().join("measures");
    brand::live::load(&[format!("[load]\nmeasure_seconds = 1\nmeasure_folder = \"{}\"\n", folder.display())]);
    (dir, folder)
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn servers_come_when_work_arrives_share_it_and_leave_without_losing_any() {
    let Some(place) = Place::new() else { return };
    let (dir, folder) = measured();
    let log = dir.path().join("ran.log");
    let first = started(&place).await;
    let mut tracking = Tracking {
        servers: vec![first],
        gone: Vec::new(),
        out_at: None,
        in_at: None,
        most: 1,
        spread: BTreeMap::new(),
        began: Instant::now(),
    };
    let mut ids = made(&tracking.servers[0], &log, (0, 16, 8));
    let all = ids.clone();
    tracking.until(&place, &folder, "the first work ends", |tracking| tracking.ended(&all) == all.len()).await;
    assert_eq!(tracking.most, MOST, "as many servers as allowed");
    let shared = tracking.spread.values().filter(|most| **most > 0).count();
    assert!(shared >= MOST, "the new ones worked too: {:?}", tracking.spread);
    assert!(tracking.spread.values().all(|most| *most <= 3), "none above its capacity: {:?}", tracking.spread);
    let calm = tracking.began.elapsed().as_secs();
    ids.extend(made(&tracking.servers[0], &log, (16, 3, 25)));
    let three = ids[16..].to_vec();
    tracking.until(&place, &folder, "the long work ends and one server stays", |tracking| tracking.ended(&three) == three.len() && tracking.servers.len() == 1).await;
    for server in &mut tracking.gone {
        server.stopped().await;
    }
    assert_eq!(tracking.ended(&ids), ids.len(), "nothing was lost");
    let runs = ran(&log);
    assert_eq!(runs.len(), ids.len());
    assert!(runs.iter().all(|(n, times)| *times == 1 || n.parse::<usize>().is_ok_and(|n| n >= 16)), "{runs:?}");
    assert!(tracking.servers[0].store.queued_items().expect("queue").is_empty());
    let again = runs.values().filter(|times| **times > 1).count();
    eprintln!(
        "items={} most_servers={} first_wave_ended_at={calm}s left={} interrupted_and_run_again={again} most_at_once_per_server={:?} total={}s",
        ids.len(),
        tracking.most,
        tracking.gone.len(),
        tracking.spread.values().collect::<Vec<_>>(),
        tracking.began.elapsed().as_secs()
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
async fn a_server_tells_how_much_it_does_stops_telling_when_it_leaves_and_answers_people_even_when_full() {
    let Some(place) = Place::new() else { return };
    let (dir, folder) = measured();
    let log = dir.path().join("ran.log");
    let mut one = started(&place).await;
    one.known().await;
    let ids = made(&one, &log, (0, CAPACITY + 2, 15));
    until("it is full and the rest waits", || async {
        told(&folder).get(one.node()).is_some_and(|line| line["work"] == 3 && line["waiting"] == 2 && line["load"] == 5.0)
    })
    .await;
    let (_, items) = one.get("/api/items").await;
    let waits = |item: &&Value| item["attention"]["badge"]["said"]["key"] == "waiting_server";
    assert_eq!(items.as_array().expect("items").iter().filter(waits).count(), 2, "{items}");
    assert_eq!(one.message("responda").await.0, 204, "a person is never refused");
    one.prompted(&["oi", "responda"]).await;
    let node = one.node().to_owned();
    one.ask_to_stop();
    until("it is leaving", || async { one.get("/readyz").await.0 == 503 }).await;
    until("it tells nothing more", || async { !folder.join(format!("{node}.json")).exists() }).await;
    let two = started(&place).await;
    let give_up = Instant::now() + WITHIN;
    while !ids.iter().all(|id| two.store.item(&ItemId::from(id.as_str())).ok().flatten().is_some_and(|item| item.is_finished())) {
        assert!(Instant::now() < give_up, "what it did goes on elsewhere");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    one.stopped().await;
}
