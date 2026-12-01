use std::path::Path;

use axum::http::HeaderMap;
use store::Store;

use crate::auth::session::hashed;
use crate::auth::settings::now;

const KIND: &str = "mcp";
const LASTS: i64 = 30 * 86_400;

pub fn ready(data: &Path, store: &Store) -> Result<(), String> {
    let token = super::token(data).map_err(|error| error.to_string())?;
    if store.database().shared() { kept(store, &token) } else { Ok(()) }
}

fn kept(store: &Store, token: &str) -> Result<(), String> {
    let now = now();
    store.keep_server_token(KIND, &hashed(token), now, now + LASTS).map_err(|error| error.to_string())
}

pub fn opens(data: &Path, store: &Store, headers: &HeaderMap) -> bool {
    let token = super::token(data).unwrap_or_default();
    if !store.database().shared() {
        return super::authorized(headers, &token);
    }
    known(store, &token, headers)
}

fn known(store: &Store, token: &str, headers: &HeaderMap) -> bool {
    let given = super::bearer(headers);
    if given.is_empty() {
        return false;
    }
    let own = super::authorized(headers, token);
    let until = store.server_token(KIND, &hashed(given), now()).unwrap_or_else(|error| {
        tracing::warn!(%error, "the tokens of the MCP resources could not be read");
        None
    });
    if (own || until.is_some())
        && until.is_none_or(|until| until - now() < LASTS / 2)
        && let Err(error) = kept(store, given)
    {
        tracing::warn!(%error, "the token of the MCP resources could not be renewed");
    }
    own || until.is_some()
}

#[cfg(test)]
mod tests {
    use axum::http::{HeaderValue, header};

    use super::*;

    fn bearer(token: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        let value = HeaderValue::from_str(&format!("Bearer {token}")).unwrap_or(HeaderValue::from_static(""));
        headers.insert(header::AUTHORIZATION, value);
        headers
    }

    #[test]
    fn the_token_of_one_server_opens_the_others_and_is_kept_hashed() {
        let store = Store::in_memory(0).expect("store");
        kept(&store, "of-a").expect("kept");
        assert!(known(&store, "of-b", &bearer("of-a")));
        assert!(known(&store, "of-b", &bearer("of-b")));
        assert!(known(&store, "of-a", &bearer("of-b")), "a token used where it was made is known everywhere");
        assert!(!known(&store, "of-b", &bearer("of-c")));
        assert!(!known(&store, "", &bearer("")));
        assert_eq!(store.server_token(KIND, "of-a", now()).expect("read"), None, "only its hash is kept");
    }

    #[test]
    #[ignore = "needs a PostgreSQL in DATABASE_TEST_URL"]
    fn the_token_file_of_one_server_opens_the_other() {
        let Some(place) = crate::two_servers::postgres() else { return };
        let (a, b) = (tempfile::tempdir().expect("a"), tempfile::tempdir().expect("b"));
        ready(a.path(), &place.servers[0]).expect("a");
        ready(b.path(), &place.servers[1]).expect("b");
        let of_a = super::super::token(a.path()).expect("token");
        assert!(opens(b.path(), &place.servers[1], &bearer(&of_a)));
        assert!(!opens(b.path(), &place.servers[1], &bearer("nothing")));
    }
}
