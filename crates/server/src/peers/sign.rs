use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::http::{HeaderMap, HeaderName, HeaderValue, Method};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use domain::principal::Principal;
use platform::crypto::{hex, hmac_sha256, random, sha256};

pub const PREFIX: &str = "x-peer-";
pub const SIGNATURE: &str = "x-peer-signature";
pub const PERSON: &str = "x-peer-person";
pub const VERIFIED: &str = "x-peer-verified";
pub const STRANGE: &str = "the signature does not match";
const FROM: &str = "x-peer-from";
const TO: &str = "x-peer-to";
const AT: &str = "x-peer-at";
const NONCE: &str = "x-peer-nonce";
const DIGEST: &str = "x-peer-digest";
const NONCE_BYTES: usize = 18;

fn stands_for() -> Duration {
    brand::coordination::SIGNATURE_SECONDS.seconds(5..=3600, 60)
}

pub struct Sent<'a> {
    pub method: &'a Method,
    pub path: &'a str,
    pub body: &'a [u8],
}

#[derive(Debug, Default)]
pub struct Nonces(Mutex<HashMap<String, Instant>>);

impl Nonces {
    fn fresh(&self, nonce: &str) -> bool {
        let mut seen = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let kept = stands_for() * 3;
        seen.retain(|_, at| at.elapsed() < kept);
        seen.insert(nonce.to_owned(), Instant::now()).is_none()
    }
}

pub fn person_text(person: Option<&Principal>) -> String {
    person.and_then(|person| serde_json::to_vec(person).ok()).map_or_else(String::new, |text| URL_SAFE_NO_PAD.encode(text))
}

pub fn person_in(headers: &HeaderMap) -> Option<Principal> {
    let text = headers.get(PERSON)?.to_str().ok()?;
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(text).ok()?).ok()
}

fn signature(key: &[u8], named: [&str; 6], (method, path): (&Method, &str)) -> String {
    let [from, to, at, nonce, person, digest] = named;
    let text = [from, to, at, nonce, person, digest, method.as_str(), path].join("\n");
    hex(&hmac_sha256(key, text.as_bytes()))
}

pub fn signed(
    key: &[u8],
    (from, to, at): (&str, &str, i64),
    person: Option<&Principal>,
    sent: &Sent<'_>,
) -> Result<HeaderMap, String> {
    let (at, nonce) = (at.to_string(), URL_SAFE_NO_PAD.encode(random(NONCE_BYTES)?));
    let person = person_text(person);
    let digest = hex(&sha256(sent.body));
    let signature = signature(key, [from, to, &at, &nonce, &person, &digest], (sent.method, sent.path));
    let mut headers = HeaderMap::new();
    let named = [FROM, TO, AT, NONCE, PERSON, DIGEST, SIGNATURE];
    for (name, text) in named.into_iter().zip([from, to, &at, &nonce, &person, &digest, &signature]) {
        let value = HeaderValue::from_str(text).map_err(|error| error.to_string())?;
        headers.insert(HeaderName::from_static(name), value);
    }
    Ok(headers)
}

fn same(one: &str, two: &str) -> bool {
    one.len() == two.len() && one.bytes().zip(two.bytes()).fold(0_u8, |differs, (a, b)| differs | (a ^ b)) == 0
}

pub fn holds(digest: &str, body: &[u8]) -> bool {
    same(digest, &hex(&sha256(body)))
}

pub fn verified(
    key: &[u8],
    (me, now): (&str, i64),
    nonces: &Nonces,
    headers: &HeaderMap,
    asked: (&Method, &str),
) -> Result<String, &'static str> {
    let text = |name: &str| {
        let mut all = headers.get_all(name).iter();
        let only = all.next().and_then(|value| value.to_str().ok());
        only.filter(|_| all.next().is_none()).ok_or("a header is missing")
    };
    let (from, to, at, nonce) = (text(FROM)?, text(TO)?, text(AT)?, text(NONCE)?);
    let (person, digest) = (text(PERSON)?, text(DIGEST)?);
    if !same(text(SIGNATURE)?, &signature(key, [from, to, at, nonce, person, digest], asked)) {
        return Err(STRANGE);
    }
    if to != me {
        return Err("it was meant for another server");
    }
    let at: i64 = at.parse().map_err(|_| "the time is not a number")?;
    if now.abs_diff(at) > u64::try_from(stands_for().as_millis()).unwrap_or(0) {
        return Err("it is too old");
    }
    if nonces.fresh(nonce) { Ok(digest.to_owned()) } else { Err("it was already used") }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &[u8] = b"k";
    const NOW: i64 = 1_800_000_000_000;

    fn sent<'a>(path: &'a str, body: &'a [u8]) -> Sent<'a> {
        Sent { method: &Method::POST, path, body }
    }

    fn ana() -> Principal {
        Principal::local("ana@example.com")
    }

    fn headers(to: &str) -> HeaderMap {
        signed(KEY, ("a", to, NOW), Some(&ana()), &sent("/api/x?y=1", b"body")).expect("signed")
    }

    fn checked(nonces: &Nonces, me: &str, headers: &HeaderMap, sent: &Sent<'_>) -> Result<(), &'static str> {
        let digest = verified(KEY, (me, NOW), nonces, headers, (sent.method, sent.path))?;
        if holds(&digest, sent.body) { Ok(()) } else { Err("the body") }
    }

    #[test]
    fn what_another_server_signed_is_believed_once_and_only_by_the_one_it_was_for() {
        let nonces = Nonces::default();
        let given = headers("b");
        assert_eq!(checked(&nonces, "b", &given, &sent("/api/x?y=1", b"body")), Ok(()));
        assert_eq!(person_in(&given), Some(ana()));
        assert_eq!(checked(&nonces, "b", &given, &sent("/api/x?y=1", b"body")), Err("it was already used"));
        assert!(checked(&Nonces::default(), "c", &given, &sent("/api/x?y=1", b"body")).is_err());
    }

    #[test]
    fn nothing_of_it_can_be_changed_and_without_the_secret_nothing_is_signed() {
        let refused = |headers: &HeaderMap, sent: Sent<'_>| checked(&Nonces::default(), "b", headers, &sent).is_err();
        let given = headers("b");
        assert!(refused(&given, sent("/api/other", b"body")));
        assert!(refused(&given, sent("/api/x?y=1", b"other")));
        assert!(refused(&given, Sent { method: &Method::DELETE, path: "/api/x?y=1", body: b"body" }));
        for (name, value) in [(FROM, "z"), (AT, "1"), (NONCE, "other"), (PERSON, "e30"), (DIGEST, "00")] {
            let mut changed = given.clone();
            changed.insert(HeaderName::from_static(name), HeaderValue::from_static(value));
            assert!(refused(&changed, sent("/api/x?y=1", b"body")), "{name}");
        }
        let mut twice = given.clone();
        twice.append(HeaderName::from_static(PERSON), HeaderValue::from_static("e30"));
        assert!(refused(&twice, sent("/api/x?y=1", b"body")));
        let forged = signed(b"other", ("a", "b", NOW), None, &sent("/api/x?y=1", b"body")).expect("signed");
        assert!(refused(&forged, sent("/api/x?y=1", b"body")));
        assert!(refused(&HeaderMap::new(), sent("/api/x?y=1", b"body")));
    }

    #[test]
    fn what_was_signed_too_long_ago_is_refused() {
        let at = (NOW - 61_000).to_string();
        let digest = hex(&sha256(b""));
        let signature = signature(KEY, ["a", "b", &at, "n", "", &digest], (&Method::POST, "/p"));
        let mut headers = HeaderMap::new();
        let named = [FROM, TO, AT, NONCE, PERSON, DIGEST, SIGNATURE];
        for (name, text) in named.into_iter().zip(["a", "b", &at, "n", "", &digest, &signature]) {
            headers.insert(HeaderName::from_static(name), HeaderValue::from_str(text).expect("value"));
        }
        assert_eq!(checked(&Nonces::default(), "b", &headers, &sent("/p", b"")), Err("it is too old"));
    }
}
