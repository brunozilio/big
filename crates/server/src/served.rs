use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use objects::{Got, Key, Meta, Objects, Span};

use crate::error::{ApiError, ApiResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wanted {
    Whole,
    Part(Span),
    Outside,
}

fn wanted(range: &str, size: u64) -> Wanted {
    let Some((start, end)) = range.trim().strip_prefix("bytes=").and_then(|range| range.split_once('-')) else {
        return Wanted::Whole;
    };
    if end.contains(',') {
        return Wanted::Whole;
    }
    let last = size.saturating_sub(1);
    let (start, end) = match (start.trim().parse::<u64>(), end.trim().parse::<u64>()) {
        (Ok(start), Ok(end)) if start <= end => (start, end.min(last)),
        (Ok(start), Err(_)) if end.trim().is_empty() => (start, last),
        (Err(_), Ok(tail)) if start.trim().is_empty() && tail > 0 => (size.saturating_sub(tail), last),
        (Err(_), Ok(0)) if start.trim().is_empty() => return Wanted::Outside,
        _ => return Wanted::Whole,
    };
    if start > last || size == 0 { Wanted::Outside } else { Wanted::Part(Span { start, end }) }
}

fn tag(meta: &Meta) -> Option<String> {
    meta.sha256.as_ref().map(|sha256| format!("\"{sha256}\""))
}

fn asked(headers: &HeaderMap, meta: &Meta) -> Wanted {
    let text = |name| headers.get(name).and_then(|value| value.to_str().ok());
    let Some(range) = text(header::RANGE) else { return Wanted::Whole };
    match text(header::IF_RANGE) {
        Some(known) if tag(meta).as_deref() != Some(known.trim()) => Wanted::Whole,
        _ => wanted(range, meta.size),
    }
}

fn outside(size: u64) -> Response {
    (StatusCode::RANGE_NOT_SATISFIABLE, [(header::CONTENT_RANGE, format!("bytes */{size}"))]).into_response()
}

fn streamed(got: Got) -> Response {
    let (status, size) = match got.span {
        Some(span) => (StatusCode::PARTIAL_CONTENT, span.end - span.start + 1),
        None => (StatusCode::OK, got.meta.size),
    };
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(size));
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    let range = got.span.map(|span| format!("bytes {}-{}/{}", span.start, span.end, got.meta.size));
    let texts = [(header::CONTENT_RANGE, range), (header::ETAG, tag(&got.meta))];
    for (name, value) in texts {
        if let Some(value) = value.and_then(|value| HeaderValue::try_from(value).ok()) {
            headers.insert(name, value);
        }
    }
    (status, headers, Body::from_stream(got.body.into_stream())).into_response()
}

pub async fn object(objects: &Objects, key: &Key, headers: &HeaderMap) -> ApiResult<Option<Response>> {
    let span = if headers.contains_key(header::RANGE) {
        let Some(meta) = objects.head(key).await.map_err(unreached)? else { return Ok(None) };
        match asked(headers, &meta) {
            Wanted::Whole => None,
            Wanted::Part(span) => Some(span),
            Wanted::Outside => return Ok(Some(outside(meta.size))),
        }
    } else {
        None
    };
    Ok(objects.get(key, span).await.map_err(unreached)?.map(streamed))
}

pub fn unreached(error: objects::Failure) -> ApiError {
    match error {
        objects::Failure::Auth(_) | objects::Failure::Transient(_) => ApiError::upstream(error),
        _ => ApiError::failed(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_range_is_read_as_browsers_send_it_and_anything_else_gets_the_whole() {
        let part = |start, end| Wanted::Part(Span { start, end });
        assert_eq!(wanted("bytes=0-99", 1000), part(0, 99));
        assert_eq!(wanted("bytes=900-", 1000), part(900, 999));
        assert_eq!(wanted("bytes=900-5000", 1000), part(900, 999));
        assert_eq!(wanted("bytes=-100", 1000), part(900, 999));
        assert_eq!(wanted("bytes=-5000", 1000), part(0, 999));
        for outside in ["bytes=1000-", "bytes=2000-3000", "bytes=-0"] {
            assert_eq!(wanted(outside, 1000), Wanted::Outside, "{outside}");
        }
        assert_eq!(wanted("bytes=0-", 0), Wanted::Outside);
        for whole in ["items=0-1", "bytes=5-1", "bytes=0-1,4-5", "bytes=a-b", "bytes", "bytes=-"] {
            assert_eq!(wanted(whole, 1000), Wanted::Whole, "{whole}");
        }
    }
}
