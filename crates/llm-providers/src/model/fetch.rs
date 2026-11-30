use std::io::Read;

use super::CancellationToken;
use super::http::{Http, NetHttp};

#[derive(Debug, Default, Clone, Copy)]
pub struct NetFetch;

impl processes::Fetch for NetFetch {
    fn get(&self, url: &str, headers: &[(String, String)]) -> Result<(u16, Box<dyn Read + Send>), String> {
        let never = CancellationToken::new();
        let response = platform::runtime::block_on(NetHttp.get_stream(url, headers, &never))
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())?;
        Ok((response.status, Box::new(response.body)))
    }
}
