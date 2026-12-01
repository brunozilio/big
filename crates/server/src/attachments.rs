use std::path::Path;

use axum::extract::multipart::{Field, MultipartError};
use axum::extract::{Multipart, Path as Segment, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::Response;
use domain::principal::Principal;
use objects::{ATTACHMENTS, Key, Objects, Put, Reference, Spooled};
use serde_json::{Value, json};

use crate::error::{ApiError, ApiResult, json as reply, said};
use crate::served::unreached;
use crate::state::{Ctx, Shared};

pub fn random_id() -> ApiResult<String> {
    let mut bytes = [0_u8; 12];
    getrandom::fill(&mut bytes).map_err(ApiError::failed)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

const UNNAMED: &str = "anexo";

pub fn find(objects: &Objects, id: &str) -> objects::Result<Option<Key>> {
    if !objects::hexadecimal(id) {
        return Ok(None);
    }
    objects.now().first(&format!("{ATTACHMENTS}/{id}/"))
}

pub fn referred(shared: &Shared, person: &Principal, ids: &Value, reader: &str) -> ApiResult<Vec<String>> {
    let store = &shared.backend.store;
    let listed = ids.as_array().map(Vec::as_slice).unwrap_or_default();
    let mut found = Vec::new();
    for id in listed.iter().filter_map(Value::as_str) {
        let Some(key) = find(&shared.backend.objects, id).map_err(unreached)? else { continue };
        let seen = !crate::scope::shared_mode() || crate::storage_access::sees_attachment(store, person.owner(), id)?;
        if seen && store.attachment_used(id)? {
            store.share_attachment(id, reader)?;
            found.push(Reference(key).to_string());
        }
    }
    Ok(found)
}

pub fn limit_mb() -> usize {
    brand::attachments::LIMIT_MB.trim().parse().unwrap_or(10)
}

fn most_bytes() -> u64 {
    limit_mb() as u64 * 1024 * 1024
}

fn too_large() -> ApiError {
    let most = limit_mb();
    ApiError::new(
        axum::http::StatusCode::PAYLOAD_TOO_LARGE,
        "too_large",
        said(
            format!("The attachment is over {most} MB."),
            format!("El adjunto supera los {most} MB."),
            format!("O anexo passa de {most} MB."),
        ),
    )
}

fn unread(error: &MultipartError) -> ApiError {
    if error.status() == axum::http::StatusCode::PAYLOAD_TOO_LARGE {
        return crate::error::body_too_large();
    }
    ApiError::bad(error.to_string())
}

async fn spooled(objects: &Objects, field: &mut Field<'_>) -> ApiResult<Spooled> {
    let mut spool = objects.spool().map_err(ApiError::failed)?;
    while let Some(chunk) = field.chunk().await.map_err(|error| unread(&error))? {
        if spool.size() + chunk.len() as u64 > most_bytes() {
            return Err(too_large());
        }
        spool.write(&chunk).map_err(ApiError::failed)?;
    }
    spool.finish().map_err(ApiError::failed)
}

async fn kept(ctx: &Ctx, owner: &str, name: &str, spooled: Spooled) -> ApiResult<String> {
    let id = random_id()?;
    let key = Key::of(ATTACHMENTS, &[&id, name]).map_err(ApiError::failed)?;
    let store = &ctx.backend.store;
    store.attachment_uploaded(&id, owner)?;
    match ctx.backend.objects.put(&key, spooled, Put::of(kind_of(name)).if_absent()).await {
        Ok(_) => Ok(id),
        Err(error) => {
            store.forget_attachment(&id)?;
            Err(unreached(error))
        }
    }
}

pub async fn upload(
    State(ctx): State<Ctx>,
    axum::Extension(person): axum::Extension<Principal>,
    mut form: Multipart,
) -> ApiResult<Response> {
    while let Some(mut field) = form.next_field().await.map_err(|error| unread(&error))? {
        if field.name() != Some("file") {
            continue;
        }
        let name = objects::file_name(field.file_name().unwrap_or(UNNAMED), UNNAMED);
        let spooled = spooled(&ctx.backend.objects, &mut field).await?;
        let size = spooled.size();
        let id = kept(&ctx, person.owner(), &name, spooled).await?;
        return Ok(reply(json!({ "id": id, "name": name, "size": size })));
    }
    Err(ApiError::bad(said(
        "Send the file in the file field.",
        "Envía el archivo en el campo file.",
        "Envie o arquivo no campo file.",
    )))
}

const KINDS: [(&str, &str); 12] = [
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
    ("webm", "video/webm"),
    ("mp4", "video/mp4"),
    ("txt", "text/plain; charset=utf-8"),
    ("log", "text/plain; charset=utf-8"),
    ("json", "application/json"),
    ("html", "text/plain; charset=utf-8"),
    ("zip", "application/zip"),
];

pub fn kind_of(name: &str) -> &'static str {
    let extension = Path::new(name).extension().map(|found| found.to_string_lossy().to_lowercase()).unwrap_or_default();
    KINDS.iter().find(|(known, _)| *known == extension).map_or("application/octet-stream", |(_, kind)| kind)
}

fn missing() -> ApiError {
    ApiError::missing(said("There is no such attachment.", "No existe ese adjunto.", "Não há esse anexo."))
}

pub async fn download(
    State(ctx): State<Ctx>,
    headers: HeaderMap,
    Segment(id): Segment<String>,
) -> ApiResult<Response> {
    if !objects::hexadecimal(&id) {
        return Err(missing());
    }
    let objects = &ctx.backend.objects;
    let found = objects.first(&format!("{ATTACHMENTS}/{id}/")).await.map_err(unreached)?;
    let key = found.ok_or_else(missing)?;
    let mut response = crate::served::object(objects, &key, &headers).await?.ok_or_else(missing)?;
    let disposition = format!("inline; filename=\"{}\"", objects::file_name(key.name(), UNNAMED));
    let texts = [(header::CONTENT_TYPE, kind_of(key.name()).to_owned()), (header::CONTENT_DISPOSITION, disposition)];
    for (name, value) in texts {
        response.headers_mut().insert(name, HeaderValue::try_from(value).map_err(ApiError::failed)?);
    }
    response.headers_mut().insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_attachment_is_found_only_by_the_hex_id_of_its_folder() {
        let dir = tempfile::tempdir().expect("dir");
        let objects = Objects::folder(dir.path());
        let key = Key::of(ATTACHMENTS, &["ab", "a.txt"]).expect("key");
        objects.now().put(&key, b"x".to_vec(), Put::of("text/plain")).expect("put");
        assert_eq!(find(&objects, "ab"), Ok(Some(key)));
        for wrong in ["zz", "../x", "a", ""] {
            assert_eq!(find(&objects, wrong), Ok(None), "{wrong}");
        }
    }

    #[test]
    fn evidence_is_served_with_its_kind_and_html_never_renders() {
        assert_eq!(kind_of("shot.PNG"), "image/png");
        assert_eq!(kind_of("run.webm"), "video/webm");
        assert_eq!(kind_of("page.html"), "text/plain; charset=utf-8");
        assert_eq!(kind_of("trace"), "application/octet-stream");
    }
}
