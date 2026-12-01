use std::net::{IpAddr, SocketAddr, ToSocketAddrs, UdpSocket};

const DETECTED: &str = "auto";
const DATABASE_PORT: u16 = 5432;

fn toward(reached: SocketAddr) -> Option<IpAddr> {
    let any: SocketAddr = if reached.is_ipv4() { ([0, 0, 0, 0], 0).into() } else { ([0_u16; 8], 0).into() };
    let socket = UdpSocket::bind(any).ok()?;
    socket.connect(reached).ok()?;
    Some(socket.local_addr().ok()?.ip())
}

fn on_the_way_to(database: &str) -> Option<IpAddr> {
    let parsed = url::Url::parse(database).ok()?;
    let host = parsed.host_str()?.trim_start_matches('[').trim_end_matches(']').to_owned();
    let reached = (host.as_str(), parsed.port().unwrap_or(DATABASE_PORT)).to_socket_addrs().ok()?;
    reached.into_iter().find_map(toward)
}

fn at(ip: IpAddr, port: u16) -> String {
    format!("http://{}", SocketAddr::new(ip, port))
}

fn detected(listening: SocketAddr, database: &str) -> Result<String, String> {
    let ip = if listening.ip().is_unspecified() { on_the_way_to(database) } else { Some(listening.ip()) };
    let ip = ip.ok_or("the address other servers reach this one at could not be detected; write it in [coordination]")?;
    if ip.is_loopback() {
        return Err("this server only listens on this computer; other servers cannot reach it".to_owned());
    }
    Ok(at(ip, listening.port()))
}

fn written(configured: &str, port: u16) -> Result<String, String> {
    let whole = if configured.contains("://") { configured.to_owned() } else { format!("http://{configured}") };
    let parsed = url::Url::parse(&whole).map_err(|error| format!("[coordination] address: {error}"))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(format!("[coordination] address: {configured} is not an http address"));
    }
    let whole = whole.trim_end_matches('/').to_owned();
    let written = whole.split_once("://").map_or("", |(_, rest)| rest).split('/').next().unwrap_or_default();
    let ported = written.rsplit_once(':').is_some_and(|(_, port)| port.chars().all(|digit| digit.is_ascii_digit()));
    let named = configured.contains("://") || ported;
    Ok(if named { whole } else { format!("{whole}:{port}") })
}

pub fn reachable(configured: &str, listening: SocketAddr, database: &str) -> Result<Option<String>, String> {
    match configured.trim() {
        "" => Ok(None),
        DETECTED => detected(listening, database).map(Some),
        configured => written(configured, listening.port()).map(Some),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listening(text: &str) -> SocketAddr {
        text.parse().expect("address")
    }

    #[test]
    fn an_address_is_only_given_to_the_other_servers_when_it_is_asked_for() {
        let open = listening("0.0.0.0:7420");
        assert_eq!(reachable("", open, ""), Ok(None));
        assert_eq!(reachable("10.0.0.5", open, ""), Ok(Some("http://10.0.0.5:7420".to_owned())));
        assert_eq!(reachable("app-1.inside:80", open, ""), Ok(Some("http://app-1.inside:80".to_owned())));
        assert_eq!(reachable("https://app-1.inside/", open, ""), Ok(Some("https://app-1.inside".to_owned())));
        assert_eq!(reachable("[fd00::5]", open, ""), Ok(Some("http://[fd00::5]:7420".to_owned())));
        assert!(reachable("ftp://x", open, "").is_err());
        assert!(reachable("http://", open, "").is_err());
    }

    #[test]
    fn a_detected_address_is_the_one_the_database_is_reached_from_and_never_the_loopback() {
        assert_eq!(reachable("auto", listening("10.1.2.3:80"), ""), Ok(Some("http://10.1.2.3:80".to_owned())));
        assert!(reachable("auto", listening("127.0.0.1:80"), "").is_err());
        assert!(reachable("auto", listening("0.0.0.0:80"), "postgres://u@127.0.0.1:5432/db").is_err());
        assert!(reachable("auto", listening("0.0.0.0:80"), "not a url").is_err());
        assert_eq!(on_the_way_to("postgres://u@127.0.0.1/db"), Some(IpAddr::from([127, 0, 0, 1])));
    }
}
