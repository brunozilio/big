use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use super::Api;

const STARTS_WITHIN: Duration = Duration::from_secs(60);
const LOOKS_EVERY: Duration = Duration::from_millis(100);

pub fn api(data: &Path, folder: &Path) -> Result<Api, String> {
    let url = match crate::instance::address(data) {
        Some(url) => url,
        None => started(data, folder)?,
    };
    let file = data.join(server::CLI_TOKEN_FILE);
    let token = std::fs::read_to_string(&file).map_err(|error| format!("{}: {error}", file.display()))?;
    Api::at(&url, &token, true)
}

fn started(data: &Path, folder: &Path) -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let mut command = platform::command(exe);
    command.args(["--no-open", "--until-idle"]).current_dir(folder);
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    platform::apart(&mut command);
    let mut child = command.spawn().map_err(|error| format!("{} did not start: {error}", brand::NAME))?;
    let since = Instant::now();
    while since.elapsed() < STARTS_WITHIN {
        if let Some(url) = crate::instance::address(data) {
            return Ok(url);
        }
        if let Ok(Some(status)) = child.try_wait()
            && !status.success()
        {
            return Err(format!("{} did not start ({status}); run `{}` to see why", brand::NAME, brand::COMMAND));
        }
        std::thread::sleep(LOOKS_EVERY);
    }
    Err(format!("{} took too long to start; run `{}` to see why", brand::NAME, brand::COMMAND))
}
