use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(100);
const ASK_WAIT: Duration = Duration::from_secs(2);

pub fn free_port() -> Result<u16, String> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|error| format!("no free port: {error}"))?;
    listener.local_addr().map(|address| address.port()).map_err(|error| format!("no free port: {error}"))
}

pub fn answers_ok(port: u16, path: &str) -> bool {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let Ok(mut stream) = TcpStream::connect_timeout(&address, ASK_WAIT) else { return false };
    let _ = stream.set_read_timeout(Some(ASK_WAIT));
    let _ = stream.set_write_timeout(Some(ASK_WAIT));
    let asked = format!("GET {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    if stream.write_all(asked.as_bytes()).is_err() {
        return false;
    }
    let mut head = [0_u8; 32];
    let mut read = 0;
    while read < head.len() {
        match stream.read(&mut head[read..]) {
            Ok(0) | Err(_) => break,
            Ok(more) => read += more,
        }
    }
    let status = String::from_utf8_lossy(&head[..read]);
    let code = status.split_whitespace().nth(1).and_then(|code| code.parse::<u16>().ok());
    code.is_some_and(|code| (200..300).contains(&code))
}

pub fn wait_http(
    port: u16,
    path: &str,
    wait: Duration,
    alive: &dyn Fn() -> bool,
    stop: &AtomicBool,
) -> Result<(), String> {
    let deadline = Instant::now() + wait;
    loop {
        if answers_ok(port, path) {
            return Ok(());
        }
        if !alive() {
            return Err("it stopped before it was ready".into());
        }
        if stop.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        if Instant::now() > deadline {
            return Err(format!("{path} did not answer in {}s", wait.as_secs()));
        }
        std::thread::sleep(POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn serving(status: &'static str) -> u16 {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
        let port = listener.local_addr().expect("address").port();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten().take(4) {
                let mut stream = stream;
                let mut asked = [0_u8; 256];
                let _ = stream.read(&mut asked);
                let _ = stream.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n").as_bytes());
            }
        });
        port
    }

    #[test]
    fn a_server_is_ready_when_its_path_answers_a_success() {
        assert!(answers_ok(serving("200 OK"), "/health"));
        assert!(!answers_ok(serving("503 Service Unavailable"), "/health"));
        let nobody = free_port().expect("port");
        assert!(!answers_ok(nobody, "/health"));
        let never = AtomicBool::new(false);
        let gone = wait_http(nobody, "/health", Duration::from_secs(5), &|| false, &never);
        assert_eq!(gone, Err("it stopped before it was ready".into()));
        let late = wait_http(nobody, "/health", Duration::ZERO, &|| true, &never).expect_err("late");
        assert!(late.contains("did not answer"), "{late}");
        assert_eq!(wait_http(serving("204 No Content"), "/", Duration::from_secs(5), &|| true, &never), Ok(()));
    }
}
