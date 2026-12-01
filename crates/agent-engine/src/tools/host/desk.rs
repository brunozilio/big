use domain::principal::LOCAL_USER;
use domain::workflow::desk::Opening;
use serde_json::Value;

use super::Reach;

pub const SPACE: &str = "desk";

const MOST_TITLE: usize = 120;
const MOST_DESCRIPTION: usize = 20_000;

pub fn call(reach: &Reach<'_>, name: &str, arguments: &Value) -> Result<Value, String> {
    let workspace = reach.workspace;
    let desk = workspace.services.desk.as_ref().ok_or("this run has nowhere to open a task")?;
    let asker = workspace.owner.as_deref().unwrap_or(LOCAL_USER);
    match name {
        "open" => {
            let opened = desk.0.open(asker, &workspace.session_id, &opening(arguments)?)?;
            serde_json::to_value(opened).map_err(|error| error.to_string())
        }
        other => Err(format!("ctx.{SPACE}.{other} is not a function")),
    }
}

fn opening(arguments: &Value) -> Result<Opening, String> {
    let asked: Opening = serde_json::from_value(arguments.clone()).map_err(|error| error.to_string())?;
    let title: String = asked.title.split_whitespace().collect::<Vec<_>>().join(" ");
    let title: String = title.chars().take(MOST_TITLE).collect();
    if title.is_empty() {
        return Err("title must say what the task is".into());
    }
    let description: String = asked.description.trim().chars().take(MOST_DESCRIPTION).collect();
    let application = asked.application.map(|id| id.trim().to_owned()).filter(|id| !id.is_empty());
    Ok(Opening { title, description, application })
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use domain::workflow::desk::{Desk, HostDesk, Opened};
    use serde_json::json;

    use super::super::Fence;
    use super::*;
    use crate::tools::Workspace;

    type Asked = (String, String, Opening);

    #[derive(Default)]
    struct Kept(Mutex<Vec<Asked>>);

    impl Desk for Kept {
        fn open(&self, asker: &str, session: &str, opening: &Opening) -> Result<Opened, String> {
            self.0.lock().map_err(|_| "poisoned")?.push((asker.into(), session.into(), opening.clone()));
            Ok(Opened { id: "i1".into(), title: opening.title.clone(), workflow: "w".into() })
        }
    }

    #[test]
    fn a_task_is_opened_by_the_run_s_owner_in_its_own_session_with_a_one_line_title() {
        let mut workspace = Workspace::new(std::env::temp_dir());
        let asked = |workspace: &Workspace, arguments: Value| {
            call(&Reach { workspace, fence: Fence::of(&[]), streams: None, deadline: None }, "open", &arguments)
        };
        let task = json!({ "title": " Corrigir \n o botão ", "description": " Some " });
        assert!(asked(&workspace, task.clone()).is_err(), "no task without a host that keeps them");
        let kept = Arc::new(Kept::default());
        workspace.services.desk = Some(HostDesk(Arc::clone(&kept) as Arc<dyn Desk>));
        workspace.owner = Some("u-ana".into());
        assert_eq!(asked(&workspace, task), Ok(json!({ "id": "i1", "title": "Corrigir o botão", "workflow": "w" })));
        let seen = kept.0.lock().expect("kept").clone();
        assert_eq!((seen[0].0.as_str(), seen[0].1.as_str()), ("u-ana", workspace.session_id.as_str()));
        assert_eq!(seen[0].2.description, "Some");
        assert!(asked(&workspace, json!({ "title": "  ", "description": "x" })).is_err());
        assert!(asked(&workspace, json!({ "description": "x" })).is_err());
    }
}
