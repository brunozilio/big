use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;

use axum::Extension;
use axum::extract::{Path as Segment, Query, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse, Response};
use domain::principal::Principal;
use domain::tools::artifact::{self, Artifact, Kind};
use objects::{Key, Objects};

use crate::error::{ApiError, ApiResult, json as reply, said};
use crate::served::unreached;
use crate::state::{Ctx, Shared};

fn is_source(source: &str) -> bool {
    let place = |byte: u8| byte.is_ascii_alphanumeric() || b"-._/".contains(&byte);
    source
        .strip_prefix("https://")
        .is_some_and(|rest| rest.starts_with(|first: char| first.is_ascii_alphanumeric()) && rest.bytes().all(place))
}

fn sources(declared: &str) -> String {
    let (kept, refused): (Vec<&str>, Vec<&str>) = declared.split_whitespace().partition(|source| is_source(source));
    for source in refused {
        tracing::error!(source, "an artifact source that is not a plain https address is left out");
    }
    kept.iter().fold(String::new(), |mut all, source| {
        let _ = write!(all, " {source}");
        all
    })
}

fn sandbox(scripts: &str, styles: &str, fonts: &str) -> String {
    format!(
        "sandbox allow-scripts allow-forms allow-popups allow-popups-to-escape-sandbox; \
default-src 'none'; script-src 'unsafe-inline' 'unsafe-eval'{}; style-src 'unsafe-inline'{}; font-src{} data:; \
img-src data: blob:; media-src data: blob:; worker-src blob:; form-action 'none'; base-uri 'none'",
        sources(scripts),
        sources(styles),
        sources(fonts),
    )
}

fn declared() -> String {
    use brand::artifacts::{FONTS, SCRIPTS, STYLES};
    sandbox(SCRIPTS.get(), STYLES.get(), FONTS.get())
}

const TRIES: usize = 3;

fn missing() -> ApiError {
    ApiError::missing(said("There is no such artifact.", "No existe ese artefacto.", "Não há esse artefato."))
}

async fn found(objects: &Objects, id: &str) -> ApiResult<Artifact> {
    if !artifact::valid_id(id) {
        return Err(missing());
    }
    let key = Key::of(artifact::FOLDER, &[id, artifact::META]).map_err(ApiError::failed)?;
    let meta = objects.read(&key, artifact::MAX_BYTES).await.map_err(unreached)?.ok_or_else(missing)?;
    serde_json::from_slice(&meta).map_err(ApiError::failed)
}

fn owned(shared: &Shared, person: &Principal, kept: &Artifact) -> ApiResult<bool> {
    if !crate::scope::shared_mode() {
        return Ok(true);
    }
    let owner = crate::scope::session_owner(shared, &kept.session).or_else(|| kept.owner.clone());
    owner.map_or(Ok(false), |owner| crate::scope::may_see(shared, person, &owner))
}

async fn seen(ctx: &Ctx, person: Principal, id: &str) -> ApiResult<Artifact> {
    let kept = found(&ctx.backend.objects, id).await?;
    let (shared, checked) = (Arc::clone(ctx), kept.clone());
    let allowed = crate::sessions::blocking(move || owned(&shared, &person, &checked)).await?;
    if allowed { Ok(kept) } else { Err(missing()) }
}

pub async fn meta(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    Segment(id): Segment<String>,
) -> ApiResult<Response> {
    let kept = seen(&ctx, person, &id).await?;
    Ok(reply(serde_json::to_value(kept.shown()).map_err(ApiError::failed)?))
}

fn place(kept: &Artifact) -> ApiResult<Key> {
    let base = kept.name.rsplit(['/', '\\']).next().unwrap_or_default().to_owned();
    let named = Artifact { name: base, ..kept.clone() };
    Key::of(artifact::FOLDER, &named.kept_at()).map_err(ApiError::failed)
}

async fn page(objects: &Objects, kept: &Artifact) -> ApiResult<Option<Response>> {
    let bytes = objects.read(&place(kept)?, artifact::MAX_BYTES).await.map_err(unreached)?;
    Ok(bytes.map(|bytes| artifact::wrapped(&String::from_utf8_lossy(&bytes)).into_response()))
}

async fn body(objects: &Objects, kept: &Artifact, headers: &HeaderMap) -> ApiResult<Option<Response>> {
    match kept.kind {
        Kind::Page => page(objects, kept).await,
        _ => crate::served::object(objects, &place(kept)?, headers).await,
    }
}

fn encoded(name: &str) -> String {
    name.bytes().fold(String::new(), |mut out, byte| {
        if byte.is_ascii_alphanumeric() || b".-_".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
        out
    })
}

fn disposition(name: &str, download: bool) -> String {
    let plain: String = name
        .chars()
        .map(|letter| if letter.is_ascii_alphanumeric() || ".-_ ".contains(letter) { letter } else { '_' })
        .collect();
    let how = if download { "attachment" } else { "inline" };
    format!("{how}; filename=\"{plain}\"; filename*=UTF-8''{}", encoded(name))
}

fn policy(kept: &Artifact) -> Option<String> {
    match kept.kind {
        Kind::Pdf => None,
        _ => Some(declared()),
    }
}

fn headed(kept: &Artifact, download: bool, mut response: Response) -> ApiResult<Response> {
    let texts = [
        (header::CONTENT_TYPE, Some(artifact::media_type(&kept.name).to_owned())),
        (header::CONTENT_DISPOSITION, Some(disposition(&kept.name, download))),
        (header::X_CONTENT_TYPE_OPTIONS, Some("nosniff".to_owned())),
        (header::CACHE_CONTROL, Some("no-store".to_owned())),
        (header::CONTENT_SECURITY_POLICY, policy(kept)),
    ];
    for (name, value) in texts {
        if let Some(value) = value {
            response.headers_mut().insert(name, HeaderValue::try_from(value).map_err(ApiError::failed)?);
        }
    }
    Ok(response)
}

pub async fn content(
    State(ctx): State<Ctx>,
    Extension(person): Extension<Principal>,
    headers: HeaderMap,
    Segment(id): Segment<String>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<Response> {
    let download = query.get("download").is_some_and(|value| value == "1");
    for _ in 0..TRIES {
        let kept = seen(&ctx, person.clone(), &id).await?;
        if let Some(response) = body(&ctx.backend.objects, &kept, &headers).await? {
            return headed(&kept, download, response);
        }
    }
    Err(missing())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(kind: Kind, name: &str) -> Artifact {
        Artifact {
            id: "ab".into(),
            title: "T".into(),
            name: name.into(),
            kind,
            session: String::new(),
            source: String::new(),
            published_at: 0,
            size: 0,
            revision: None,
            owner: None,
        }
    }

    #[tokio::test]
    async fn an_artifact_is_found_only_by_a_hex_id_with_its_meta_and_an_older_one_still_opens() {
        let data = tempfile::tempdir().expect("data");
        let folder = data.path().join("artifacts/ab");
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(folder.join(artifact::META), serde_json::to_vec(&kept(Kind::Page, "q.html")).expect("json"))
            .expect("meta");
        std::fs::write(folder.join("q.html"), "<p>x</p>").expect("page");
        let objects = Objects::folder(data.path());

        let older = found(&objects, "ab").await.expect("found");
        assert_eq!((older.title.as_str(), place(&older).expect("key").as_str()), ("T", "artifacts/ab/q.html"));
        let response = body(&objects, &older, &HeaderMap::new()).await.expect("read").expect("there");
        let bytes = axum::body::to_bytes(response.into_body(), 10_000).await.expect("bytes");
        assert!(String::from_utf8_lossy(&bytes).starts_with("<!doctype html>"));
        assert!(found(&objects, "../ab").await.is_err());
        assert!(found(&objects, "cd").await.is_err());
        let newer = Artifact { revision: Some("r1".into()), ..kept(Kind::Text, "../a.csv") };
        assert_eq!(place(&newer).expect("key").as_str(), "artifacts/ab/r1/a.csv");
    }

    #[test]
    fn only_a_plain_https_address_becomes_a_source_and_none_can_add_a_rule() {
        let written = "https://lib.test/npm/ http://lib.test *.lib.test https://*.test https://a.test;sandbox 'self' data:";
        let rule = sandbox(written, "https://style.test", "");
        assert!(rule.contains("script-src 'unsafe-inline' 'unsafe-eval' https://lib.test/npm/; style-src"), "{rule}");
        assert!(rule.contains("style-src 'unsafe-inline' https://style.test; font-src data:;"), "{rule}");
        assert!(rule.contains("default-src 'none'") && rule.ends_with("form-action 'none'; base-uri 'none'"), "{rule}");
        assert_eq!(rule.matches("sandbox ").count(), 1, "{rule}");
    }

    #[test]
    fn pages_run_sandboxed_and_names_survive_the_download_header() {
        assert_eq!(policy(&kept(Kind::Page, "a.html")), Some(declared()));
        assert_eq!(policy(&kept(Kind::Image, "a.svg")), Some(declared()));
        assert_eq!(policy(&kept(Kind::Pdf, "a.pdf")), None);
        assert!(declared().starts_with("sandbox ") && !declared().contains("allow-same-origin"));
        assert_eq!(
            disposition("relatório v2.html", true),
            "attachment; filename=\"relat_rio v2.html\"; filename*=UTF-8''relat%C3%B3rio%20v2.html"
        );
    }
}
