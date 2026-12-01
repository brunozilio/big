use std::path::Path;
use std::sync::Mutex;

use domain::label::{Read, SessionReads};
use domain::{EngineEvent, MemoryEdit, PromptRequest, Provenance, SessionId};
use platform::sync::Locked;

use super::store::Learned;
use super::{Memories, MemoryListing, now};
use crate::services::LocalServices;

const LARGEST: u64 = 1024 * 1024;

fn written(output: &Path) -> Option<String> {
    let meta = std::fs::metadata(output).ok().filter(|meta| meta.len() > 0 && meta.len() <= LARGEST)?;
    meta.is_file().then(|| std::fs::read_to_string(output).ok()).flatten()
}

fn resumed(request: &PromptRequest) -> Option<&SessionId> {
    let goes_on = !request.session.fork && request.session.command.is_none();
    request.session.resume.as_ref().filter(|_| goes_on)
}

pub(crate) struct Keeping {
    memories: Memories,
    request: PromptRequest,
    session: Mutex<Option<SessionId>>,
    last: Mutex<Option<String>>,
}

impl Keeping {
    pub fn of(services: &LocalServices, request: &PromptRequest) -> Option<Self> {
        let wanted = request.host.memory.is_some() && request.session.command.is_none();
        wanted.then(|| Self::over(super::of(services), request))
    }

    fn over(memories: Memories, request: &PromptRequest) -> Self {
        Self {
            memories,
            request: request.clone(),
            session: Mutex::new(resumed(request).cloned()),
            last: Mutex::default(),
        }
    }

    pub fn session(&self) -> Option<SessionId> {
        self.session.locked().clone()
    }

    pub fn observe(&self, event: &EngineEvent) {
        match event {
            EngineEvent::SessionStarted(session) => *self.session.locked() = Some(session.clone()),
            EngineEvent::ToolFinished { .. } | EngineEvent::ToolResult { .. } => self.keep(),
            event if event.is_terminal() => self.keep(),
            _ => {}
        }
    }

    fn keep(&self) {
        let Some(brief) = &self.request.host.memory else { return };
        let (Some(session), Some(edits)) = (self.session(), written(&brief.output)) else { return };
        let mut last = self.last.locked();
        if last.as_ref() == Some(&edits) {
            return;
        }
        let reads = self.request.host.credentials.reads.as_ref().map(SessionReads::held).unwrap_or_default();
        match self.memories.keep_learned(&session, &edits, reads) {
            Ok(()) => *last = Some(edits),
            Err(error) => tracing::warn!(%error, "what a run learned is not kept yet; it is tried again"),
        }
    }
}

impl Memories {
    fn keep_learned(&self, session: &SessionId, edits: &str, reads: Vec<Read>) -> std::io::Result<()> {
        let edits = self.redactor.redact(edits, &domain::redact::Known::default()).text;
        self.store.keep_learned(&session.0, &Learned { edits, reads, at: now() })
    }

    pub(super) fn learned_before(&self, request: &PromptRequest) -> Vec<Read> {
        let Some((session, brief)) = resumed(request).zip(request.host.memory.as_ref()) else { return Vec::new() };
        let Some(learned) = self.learned(session) else { return Vec::new() };
        let brought = match brief.output.parent() {
            Some(folder) => std::fs::create_dir_all(folder).and_then(|()| std::fs::write(&brief.output, &learned.edits)),
            None => Ok(()),
        };
        if let Err(error) = brought {
            tracing::warn!(%error, "what an earlier run learned was not brought to its file; it is applied at the end");
        }
        learned.reads
    }

    fn learned(&self, session: &SessionId) -> Option<Learned> {
        self.store.learned(&session.0).unwrap_or_else(|error| {
            tracing::warn!(%error, "what an earlier run learned could not be read");
            None
        })
    }

    pub(super) fn to_apply(&self, request: &PromptRequest, session: Option<&SessionId>) -> Vec<MemoryEdit> {
        let Some(brief) = &request.host.memory else { return Vec::new() };
        let kept = || session.and_then(|session| self.learned(session)).map(|learned| learned.edits);
        let json = written(&brief.output).or_else(kept);
        json.and_then(|json| domain::memory::parse_memory_edits(&json)).unwrap_or_default()
    }

    pub(super) fn apply_learned(
        &self,
        project: &Path,
        edits: &[MemoryEdit],
        by: &Provenance,
        session: Option<&SessionId>,
    ) -> Result<MemoryListing, String> {
        let Some(session) = session.filter(|session| self.learned(session).is_some()) else {
            return self.edit(project, edits, by.clone());
        };
        self.set_undo_point(project, None);
        let grouped = self.grouped(&self.shelves(project), project, edits);
        let mut changes: Vec<super::store::Change<'_>> = grouped
            .iter()
            .map(|(shelf, edits)| {
                let change: Box<dyn FnMut(&mut domain::MemoryBook) + Send> = Box::new(|book| drop(book.apply(edits, by)));
                (shelf.key(), change)
            })
            .collect();
        let applied = self.store.update_learned(&session.0, &mut changes);
        let failed = |error: std::io::Error| format!("could not save memory: {error}");
        if applied.map_err(failed)? {
            let mut books = self.lock();
            grouped.iter().for_each(|(shelf, _)| drop(books.remove(&shelf.key())));
        }
        Ok(self.load(project))
    }

    pub(super) fn forget_learned(&self, session: Option<&SessionId>) {
        let Some(session) = session else { return };
        if let Err(error) = self.store.update_learned(&session.0, &mut []) {
            tracing::warn!(%error, "what a run learned and was already settled is still kept");
        }
    }
}

#[cfg(test)]
mod tests {
    use domain::memory::scorecard::RunOutcome;
    use domain::{MemoryBrief, ModelOption, RunId};

    use super::*;
    use crate::db::testing::{Place, on_postgres};

    const EDITS: &str = r#"{"remember":[{"kind":"semantic","text":"Deploys need the VPN"}]}"#;

    fn begun(memories: &Memories, project: &Path, resume: Option<&str>) -> (PromptRequest, std::path::PathBuf) {
        let mut request = PromptRequest::plain(project.to_path_buf(), "deploy", ModelOption::new("m", "M"))
            .remembering(MemoryBrief::new(None));
        request.session.resume = resume.map(|id| SessionId(id.to_owned()));
        let request = memories.brief(RunId::new(), &request, false);
        memories.learned_before(&request);
        let output = request.host.memory.clone().expect("brief").output;
        (request, output)
    }

    fn ended(memories: &Memories, request: &PromptRequest, completed: bool) -> usize {
        let session = SessionId("s1".into());
        let outcome = RunOutcome { completed, ..RunOutcome::default() };
        let reads = super::super::reading::fresh(&[]);
        memories.finish(request, &outcome, &reads, Some(&session)).map_or(0, |applied| applied.expect("saved").added)
    }

    fn what_a_run_learned_survives_its_server_and_is_applied_once(place: &Place) {
        let project = tempfile::tempdir().expect("project");
        let (one, two) = (Memories::kept_in(place.open()), Memories::kept_in(place.open()));
        let known = |memories: &Memories| memories.load(project.path()).memories.len();

        let (request, output) = begun(&one, project.path(), None);
        let keeping = Keeping::over(one.clone(), &request);
        keeping.observe(&EngineEvent::SessionStarted(SessionId("s1".into())));
        std::fs::write(&output, EDITS).expect("written");
        keeping.observe(&EngineEvent::ToolFinished { id: "t".into() });
        std::fs::remove_file(&output).expect("the disk of a killed server goes with it");

        let (again, output) = begun(&two, project.path(), Some("s1"));
        assert_eq!(std::fs::read_to_string(&output).expect("brought"), EDITS);
        Keeping::over(two.clone(), &again).observe(&EngineEvent::Cancelled);
        assert_eq!((ended(&two, &again, false), known(&two)), (0, 0), "interrupted again, nothing is applied yet");
        assert!(!output.exists());

        let (last, output) = begun(&one, project.path(), Some("s1"));
        std::fs::remove_file(&output).expect("even if the file never comes");
        assert_eq!((ended(&one, &last, true), known(&one), known(&two)), (1, 1, 1));
        let (next, output) = begun(&two, project.path(), Some("s1"));
        assert!(!output.exists(), "nothing is left to bring");
        assert_eq!((ended(&two, &next, true), known(&two)), (0, 1));
    }

    fn a_run_that_did_not_know_it_was_applied_does_not_apply_it_again(place: &Place) {
        let project = tempfile::tempdir().expect("project");
        let (one, two) = (Memories::kept_in(place.open()), Memories::kept_in(place.open()));
        let session = SessionId("s1".into());
        one.keep_learned(&session, EDITS, Vec::new()).expect("kept");
        let (first, second) = (begun(&one, project.path(), Some("s1")).0, begun(&two, project.path(), Some("s1")).0);
        assert_eq!(ended(&one, &first, true), 1);
        drop(second);
        two.store.update_learned("s1", &mut [(String::from("k"), Box::new(|_| panic!("applied twice")))]).expect("settled");
        assert_eq!(one.load(project.path()).memories.len(), 1);
    }

    #[test]
    fn survives() {
        what_a_run_learned_survives_its_server_and_is_applied_once(&Place::file());
    }

    #[test]
    fn once() {
        a_run_that_did_not_know_it_was_applied_does_not_apply_it_again(&Place::file());
    }

    on_postgres!(
        survives_on_postgres => what_a_run_learned_survives_its_server_and_is_applied_once,
        once_on_postgres => a_run_that_did_not_know_it_was_applied_does_not_apply_it_again,
    );
}
