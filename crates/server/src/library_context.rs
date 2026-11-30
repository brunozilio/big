use std::path::Path;
use std::sync::Arc;

use domain::conversation::Entry;
use domain::principal::Principal;
use domain::workflow::ItemId;
use domain::{Image, SessionId};
use serde_json::{Value, json};
use store::ownership::{ATTACHMENT, CONNECTION};

use crate::error::{ApiError, ApiResult, said};
use crate::session_view::Shown;
use crate::state::{Ctx, Shared};

const PIECE: usize = 24_000;
const RUN: usize = 40_000;
const ENTRY: usize = 2_000;
const MOST: usize = 10;

pub struct Referred<'a> {
    pub attachments: &'a Value,
    pub sources: &'a [Value],
    pub items: &'a [String],
}

#[derive(Default)]
pub struct Gathered {
    pub context: Vec<Value>,
    pub images: Vec<Image>,
}

fn start(text: &str, most: usize) -> String {
    text.chars().take(most).collect()
}

fn end(text: &str, most: usize) -> String {
    let extra = text.chars().count().saturating_sub(most);
    text.chars().skip(extra).collect()
}

fn gone() -> ApiError {
    ApiError::missing(said(
        "One of the references no longer exists.",
        "Una de las referencias ya no existe.",
        "Uma das referências não existe mais.",
    ))
}

fn seen(shared: &Shared, person: &Principal, owner: &str) -> ApiResult<()> {
    if crate::scope::may_see(shared, person, owner)? { Ok(()) } else { Err(gone()) }
}

fn file(path: &Path, gathered: &mut Gathered) -> ApiResult<()> {
    let label = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let bytes = std::fs::read(path).map_err(ApiError::failed)?;
    if let Some(image) = Image::from_bytes(&bytes).map_err(ApiError::bad)? {
        gathered.images.push(image);
        gathered.context.push(json!({ "kind": "file", "label": label, "text": "(image)" }));
        return Ok(());
    }
    let text = String::from_utf8(bytes).ok().filter(|text| !text.contains('\0'));
    let text = text.ok_or_else(|| {
        ApiError::bad(said(
            format!("{label} is neither text nor an image, so it cannot be read here."),
            format!("{label} no es texto ni imagen, así que no se puede leer aquí."),
            format!("{label} não é texto nem imagem, então não dá para ler aqui."),
        ))
    })?;
    gathered.context.push(json!({ "kind": "file", "label": label, "text": start(&text, PIECE) }));
    Ok(())
}

fn files(shared: &Shared, person: &Principal, ids: &Value, gathered: &mut Gathered) -> ApiResult<()> {
    let listed = ids.as_array().map(Vec::as_slice).unwrap_or_default();
    for id in listed.iter().filter_map(Value::as_str).take(MOST) {
        let found = crate::attachments::paths(&shared.backend.attachments(), &json!([id]));
        let Some(path) = found.first() else { continue };
        seen(shared, person, &shared.backend.store.owner_of(ATTACHMENT, id)?)?;
        file(path, gathered)?;
    }
    Ok(())
}

async fn source(shared: &Shared, person: &Principal, wanted: &Value) -> ApiResult<Value> {
    let kind = wanted["kind"].as_str().unwrap_or_default();
    let subject = wanted["subject"].as_str().map(str::trim).unwrap_or_default();
    if subject.is_empty() {
        return Err(gone());
    }
    let label = format!("{kind} {subject}");
    let Some(spec) = crate::item_sources::resolver(shared, kind) else {
        return Ok(json!({ "kind": "source", "label": label }));
    };
    let record = crate::item_sources::record_for(shared, wanted, None, &spec.capability)?;
    seen(shared, person, &shared.backend.store.owner_of(CONNECTION, &record.id)?)?;
    let found = crate::item_sources::read(shared, &spec, &record, subject).await?;
    let text = serde_json::to_string_pretty(&found).map_err(ApiError::failed)?;
    Ok(json!({ "kind": "source", "label": label, "text": start(&text, PIECE) }))
}

fn line(entry: &Entry) -> Option<String> {
    let told = match entry {
        Entry::User(text) | Entry::Sent { text, .. } => format!("> {}", start(text, ENTRY)),
        Entry::Assistant(text) => start(text, ENTRY),
        Entry::Tool { name, summary, output, .. } => {
            let output = output.as_deref().map(|text| start(text, ENTRY / 4)).unwrap_or_default();
            format!("[{}] {output}", domain::conversation::call(name, summary))
        }
        Entry::Plan { plan, .. } => start(plan, ENTRY),
        Entry::Refused { tool, reason } => format!("[{tool}] {reason}"),
        _ => return None,
    };
    (!told.trim().is_empty()).then_some(told)
}

fn item(shared: &Shared, person: &Principal, id: &str) -> ApiResult<Value> {
    let owner = crate::scope::item_owner(shared, id)?.ok_or_else(gone)?;
    seen(shared, person, &owner)?;
    let id = ItemId::from(id);
    let orchestrator = &shared.backend.orchestrator;
    let item = orchestrator.item(&id)?.ok_or_else(gone)?;
    let steps: Vec<Value> = item
        .steps
        .iter()
        .map(|run| json!({ "step": run.id, "state": run.state, "attempt": run.attempt, "output": run.output }))
        .collect();
    let input = &item.input;
    let known = json!({
        "title": input["title"], "description": input["description"], "workflow": item.workflow,
        "status": item.status, "sources": input["sources"], "steps": steps,
    });
    let mut runs = Vec::new();
    for ran in orchestrator.item_sessions(&id)? {
        let Ok(records) = shared.backend.client.history(&SessionId(ran.session), &ran.cwd) else { continue };
        let lines: Vec<String> = Shown::of(&records).transcript.entries.iter().filter_map(line).collect();
        runs.push(json!({ "agent": ran.agent, "step": ran.step, "text": end(&lines.join("\n"), RUN) }));
    }
    let label = input["title"].as_str().unwrap_or_default();
    let text = serde_json::to_string_pretty(&known).map_err(ApiError::failed)?;
    Ok(json!({ "kind": "item", "label": label, "text": start(&text, PIECE), "runs": runs }))
}

pub async fn gather(ctx: &Ctx, person: &Principal, referred: &Referred<'_>) -> ApiResult<Gathered> {
    let mut found = Gathered::default();
    for wanted in referred.sources.iter().take(MOST) {
        found.context.push(source(ctx, person, wanted).await?);
    }
    let (shared, person, ids) = (Arc::clone(ctx), person.clone(), referred.attachments.clone());
    let items: Vec<String> = referred.items.iter().take(MOST).cloned().collect();
    crate::sessions::blocking(move || {
        files(&shared, &person, &ids, &mut found)?;
        for id in &items {
            found.context.push(item(&shared, &person, id)?);
        }
        Ok(found)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_goes_in_as_context_an_image_as_an_image_and_anything_else_is_refused() {
        let dir = tempfile::tempdir().expect("dir");
        let write = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).expect("file");
            path
        };
        let mut gathered = Gathered::default();
        file(&write("notes.md", b"keep it short"), &mut gathered).expect("text");
        file(&write("shot.png", b"\x89PNG\r\n\x1a\nrest"), &mut gathered).expect("image");
        assert_eq!(gathered.context[0], json!({ "kind": "file", "label": "notes.md", "text": "keep it short" }));
        assert_eq!((gathered.images.len(), &gathered.context[1]["label"]), (1, &json!("shot.png")));
        assert!(file(&write("a.zip", b"PK\x03\x04\x00\xff"), &mut gathered).is_err());
    }

    #[test]
    fn a_long_run_keeps_its_end_and_a_long_text_its_start() {
        assert_eq!(start("ação", 2), "aç");
        assert_eq!(end("ação", 2), "ão");
        assert_eq!(end("ab", 5), "ab");
    }
}
