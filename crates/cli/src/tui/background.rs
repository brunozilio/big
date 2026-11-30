use std::time::{Duration, Instant};

use super::app::{App, Msg};

const EVERY: Duration = Duration::from_secs(2);

#[derive(Debug, Default)]
pub struct Watch {
    asked: Option<Instant>,
    waiting: bool,
}

pub fn poll(app: &mut App) {
    if app.busy() || app.transcript.background.is_empty() || app.background.waiting {
        return;
    }
    if app.background.asked.is_some_and(|at| at.elapsed() < EVERY) {
        return;
    }
    app.background = Watch { asked: Some(Instant::now()), waiting: true };
    app.spawn(|client| {
        let running = client
            .background_jobs()
            .ok()
            .map(|jobs| jobs.into_iter().filter(|job| job.running).map(|job| job.id).collect());
        Msg::Background(running)
    });
}

pub fn arrived(app: &mut App, running: Option<Vec<String>>) {
    app.background.waiting = false;
    if let Some(running) = running {
        app.transcript.background.retain(|id| running.contains(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::tests::{chat, engine, screen};

    #[test]
    fn a_background_job_is_counted_until_it_no_longer_runs() {
        let (mut app, _data) = chat(&engine(Vec::new()));
        app.transcript.background = vec!["job-1".into(), "job-2".into()];
        assert!(screen(&app).contains("2 background"), "{}", screen(&app));
        arrived(&mut app, None);
        assert_eq!(app.transcript.background.len(), 2, "an unanswered question changes nothing");
        arrived(&mut app, Some(vec!["job-2".into()]));
        assert_eq!(app.transcript.background, ["job-2"]);
        poll(&mut app);
        assert!(app.background.waiting, "it asks again while one runs");
    }
}
