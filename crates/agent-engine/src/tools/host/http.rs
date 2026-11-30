use serde_json::{Value, json};

use super::{Reach, own_server, text};
use crate::model::http::{Http, reason};
use crate::model::{CancellationToken, ModelError};
use crate::tools::Workspace;
use crate::tools::builtin::web::{reach as guard, under};

pub const SPACE: &str = "http";

const READ: usize = 5 << 20;
pub fn call(reach: &Reach<'_>, name: &str, arguments: &Value) -> Result<Value, String> {
    match name {
        "fetch" => fetch(reach, arguments),
        "search" => search(reach, arguments),
        "reading" => Ok(reading(reach.workspace)),
        "request" | "stream.open" | "stream.next" | "stream.close" => scripted(reach, name, arguments),
        other => Err(format!("ctx.{SPACE}.{other} is not a function")),
    }
}

fn flags(web: domain::web_reading::WebReading) -> Value {
    json!({
        "mainContent": web.main_content,
        "cleanup": web.cleanup,
        "links": web.links,
        "smallPagesDirect": web.small_pages_direct,
        "formats": web.formats,
        "emptyPageError": web.empty_page_error,
    })
}

fn reading(workspace: &Workspace) -> Value {
    let mut read = flags(workspace.policy.web);
    read["configured"] = flags(domain::web_reading::WebReading::configured());
    read
}

fn fetch(reach: &Reach<'_>, arguments: &Value) -> Result<Value, String> {
    let asked = text(arguments, "url")?;
    let mut headers = vec![("User-Agent".to_owned(), brand::web::USER_AGENT.get().to_owned())];
    if let Some(accept) = arguments.get("accept").and_then(Value::as_str) {
        headers.push(("Accept".to_owned(), accept.to_owned()));
    }
    if let Some(own) = own_server::own(reach, asked) {
        return own_server::fetch(reach, own, &headers);
    }
    let url = guard::secure(asked);
    reach.fence.reaches(&domain::site::site(&url).unwrap_or_default())?;
    let Some(web) = &reach.workspace.services.network else {
        return Err(guard::refusal_by_name(&url).unwrap_or_else(|| "The web is not available to this run.".into()));
    };
    let cancel = reach.workspace.stop.token();
    under(cancel, fetched(&*web.0, &url, &headers, cancel))
}

async fn fetched(
    web: &dyn Http,
    url: &str,
    headers: &[(String, String)],
    cancel: &CancellationToken,
) -> Result<Value, String> {
    let guard::Reached { url, response } = guard::fetch(web, url, headers, cancel).await?;
    let (status, content_type) = (response.status, response.header("content-type"));
    let read = response.body.capped(cancel, READ).await;
    let bytes = match read {
        Ok(bytes) => bytes,
        Err(_) if !(200..300).contains(&status) => Vec::new(),
        Err(error) => return Err(format!("Could not read {url}: {}", reason(error))),
    };
    Ok(json!({
        "status": status,
        "url": url,
        "contentType": content_type,
        "body": String::from_utf8_lossy(&bytes),
    }))
}

fn scripted(reach: &Reach<'_>, name: &str, arguments: &Value) -> Result<Value, String> {
    let streams = reach.streams.ok_or_else(|| format!("ctx.{SPACE}.{name} is not available here"))?;
    let mut arguments = arguments.clone();
    if name.ends_with(".next") || name.ends_with(".close") {
        return own_server::scripted(reach, streams, name, &arguments);
    }
    if let Some(url) = arguments.get("url").and_then(Value::as_str) {
        if let Some(own) = own_server::own(reach, url) {
            arguments["url"] = Value::String(own);
            return own_server::scripted(reach, streams, name, &arguments);
        }
        let url = guard::secure(url);
        reach.fence.reaches(&domain::site::site(&url).unwrap_or_default())?;
        arguments["url"] = Value::String(url);
    }
    let Some(web) = &reach.workspace.services.network else {
        return Err("The web is not available to this run.".into());
    };
    let cancel = reach.workspace.stop.token();
    under(cancel, streams.call(&*web.0, name, &arguments, cancel))
}

fn search(reach: &Reach<'_>, arguments: &Value) -> Result<Value, String> {
    let query = text(arguments, "query")?;
    reach.fence.reaches_any()?;
    let cancel = reach.workspace.stop.token();
    under(cancel, searched(query, reach.workspace, cancel))
}

async fn searched(query: &str, workspace: &Workspace, cancel: &CancellationToken) -> Result<Value, String> {
    let found = match &workspace.services.search {
        Some(search) => search.0.search(query, cancel).await,
        None => None,
    };
    match found {
        Some(Ok(hits)) => Ok(json!({ "hits": hits })),
        None => Ok(json!({ "hits": [] })),
        Some(Err(ModelError::Cancelled)) => Err(ModelError::Cancelled.to_string()),
        Some(Err(error)) => {
            tracing::warn!(%error, "the account's web search failed");
            Ok(json!({ "hits": [], "failed": error.to_string() }))
        }
    }
}

#[cfg(test)]
#[path = "http_tests.rs"]
mod tests;
