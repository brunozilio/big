use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::*;

#[derive(Clone)]
struct Proxy {
    port: u16,
    deaf: Arc<AtomicUsize>,
    closed: Arc<AtomicBool>,
    opened: Arc<AtomicUsize>,
}

fn passing(mut from: TcpStream, mut to: TcpStream, at: usize, proxy: Proxy) {
    let mut bytes = [0_u8; 16_384];
    while let Ok(read) = from.read(&mut bytes) {
        if read == 0 {
            break;
        }
        if at < proxy.deaf.load(Ordering::SeqCst) {
            continue;
        }
        if to.write_all(&bytes[..read]).is_err() {
            break;
        }
    }
    if at >= proxy.deaf.load(Ordering::SeqCst) {
        let _ = to.shutdown(Shutdown::Both);
    }
}

impl Proxy {
    fn to(address: String) -> Proxy {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap_or_else(|error| panic!("{error}"));
        let port = listener.local_addr().unwrap_or_else(|error| panic!("{error}")).port();
        let proxy = Proxy { port, deaf: Arc::default(), closed: Arc::default(), opened: Arc::default() };
        let serving = proxy.clone();
        std::thread::spawn(move || {
            for client in listener.incoming().flatten() {
                if serving.closed.load(Ordering::SeqCst) {
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_secs(60));
                        drop(client);
                    });
                    continue;
                }
                let at = serving.opened.fetch_add(1, Ordering::SeqCst);
                let Ok(server) = TcpStream::connect(&address) else { continue };
                let (Ok(client_too), Ok(server_too)) = (client.try_clone(), server.try_clone()) else { continue };
                let (one, two) = (serving.clone(), serving.clone());
                std::thread::spawn(move || passing(client, server, at, one));
                std::thread::spawn(move || passing(server_too, client_too, at, two));
            }
        });
        proxy
    }

    fn deafen(&self) {
        self.deaf.store(self.opened.load(Ordering::SeqCst), Ordering::SeqCst);
    }
}

fn limits() -> Limits {
    Limits {
        connect: Duration::from_secs(1),
        silent: Duration::from_secs(1),
        idle_check: Duration::from_millis(500),
        ping: Duration::from_millis(500),
        ..Limits::default()
    }
}

fn through(schema: &str) -> Option<(Proxy, Database, Database)> {
    let (target, direct) = tests::on_schema(schema)?;
    let (before, rest) = target.url.split_once('@')?;
    let (address, path) = rest.split_once('/')?;
    let proxy = Proxy::to(address.to_owned());
    let url = format!("{before}@127.0.0.1:{}/{path}", proxy.port);
    let made = Database::postgres_within(&Target { url, ca_file: String::new() }, None, limits());
    Some((proxy, made.unwrap_or_else(|error| panic!("{error}")), direct))
}

fn one(db: &Database) -> Result<Option<i64>> {
    db.read(|conn| conn.one::<i64>("SELECT 1::BIGINT", &[]))
}

#[test]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
fn a_connection_that_goes_silent_is_left_within_the_limit_and_the_next_read_answers() {
    let Some((proxy, db, _)) = through("silent_read") else { return };
    assert_eq!(one(&db).ok(), Some(Some(1)));
    proxy.deafen();
    let began = Instant::now();
    let _ = one(&db);
    assert!(began.elapsed() < Duration::from_secs(10), "{:?}", began.elapsed());
    assert_eq!(one(&db).ok(), Some(Some(1)));
    std::thread::sleep(Duration::from_secs(1));
    proxy.deafen();
    assert_eq!(one(&db).ok(), Some(Some(1)), "one that rested is asked before it is used");
}

#[test]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
fn when_the_database_cannot_be_reached_at_all_every_reader_is_told_within_the_limit() {
    let Some((proxy, db, _)) = through("silent_all") else { return };
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| db.read(|conn| conn.query("SELECT pg_sleep(0.5)::TEXT", &[]).map(drop)));
        }
    });
    proxy.closed.store(true, Ordering::SeqCst);
    proxy.deafen();
    let began = Instant::now();
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| assert!(one(&db).is_err()));
        }
    });
    assert!(began.elapsed() < Duration::from_secs(15), "{:?}", began.elapsed());
}

#[test]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
fn a_write_cut_halfway_frees_the_lock_it_held() {
    let Some((proxy, db, direct)) = through("silent_write") else { return };
    let cut = proxy.clone();
    let written = db.write(|conn| {
        conn.batch("CREATE TABLE n (value BIGINT)")?;
        cut.deafen();
        conn.batch("INSERT INTO n VALUES (1)")
    });
    assert!(written.is_err());
    let began = Instant::now();
    direct.write(|conn| conn.batch("CREATE TABLE n (value BIGINT)")).unwrap_or_else(|error| panic!("{error}"));
    assert!(began.elapsed() < Duration::from_secs(5), "{:?}", began.elapsed());
}

#[test]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
fn a_long_write_that_is_still_working_is_not_cut_and_a_read_past_its_limit_is_ended_by_the_database() {
    let Some((_proxy, db, _)) = through("silent_long") else { return };
    let long = db.write(|conn| conn.query("SELECT pg_sleep(5)::TEXT", &[]).map(drop));
    assert!(long.is_ok(), "{long:?}");
    let (target, _) = tests::on_schema("silent_limit").unwrap_or_else(|| panic!("a schema"));
    let short = Limits { read: Duration::from_secs(1), ..limits() };
    let brief = Database::postgres_within(&target, None, short).unwrap_or_else(|error| panic!("{error}"));
    let sleep = |conn: &mut dyn Conn| conn.query("SELECT pg_sleep(3)::TEXT", &[]).map(drop);
    assert!(brief.read(sleep).is_err());
    assert!(brief.write(sleep).is_ok());
    assert_eq!(one(&brief).ok(), Some(Some(1)));
}

#[test]
#[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
fn a_listener_whose_connection_goes_silent_listens_again() {
    let Some((proxy, db, direct)) = through("silent_ear") else { return };
    let (sender, receiver) = mpsc::channel();
    let hear: Arc<dyn Fn(Heard) + Send + Sync> = Arc::new(move |heard| drop(sender.send(heard)));
    let _listening = db.listen("items", hear).unwrap_or_else(|error| panic!("{error}"));
    let wait = Duration::from_secs(10);
    assert_eq!(receiver.recv_timeout(wait).ok(), Some(Heard::Again));
    proxy.deafen();
    assert_eq!(receiver.recv_timeout(wait).ok(), Some(Heard::Again), "it listens on another connection");
    direct.write(|conn| tell(conn, "items", "kept")).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(receiver.recv_timeout(wait).ok(), Some(Heard::Told("kept".into())));
}
