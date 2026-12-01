use super::app::{App, Msg};

const SHOWN_AFTER: std::time::Duration = std::time::Duration::from_secs(1);

#[derive(Debug)]
pub struct Warming {
    model: String,
    since: std::time::Instant,
}

pub fn begin(app: &mut App) {
    let Some(model) = app.model().cloned() else { return };
    if app.warming.as_ref().is_some_and(|warming| warming.model == model.id) {
        return;
    }
    app.warming = Some(Warming { model: model.id.clone(), since: std::time::Instant::now() });
    app.spawn(move |client| {
        if let Err(error) = client.warm(&model) {
            tracing::warn!(model = model.id, %error, "a model could not be loaded ahead of the first message");
        }
        Msg::Warmed(model.id)
    });
}

pub fn ended(app: &mut App, model: &str) {
    if app.warming.as_ref().is_some_and(|warming| warming.model == model) {
        app.warming = None;
    }
}

pub fn shown(app: &App) -> Option<&'static str> {
    let warming = app.warming.as_ref()?;
    (!app.busy() && warming.since.elapsed() >= SHOWN_AFTER).then_some("loading the model")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::tests::{chat, engine, screen};

    #[test]
    fn a_model_that_takes_a_while_to_load_says_so_until_it_is_ready() {
        let (mut app, _data) = chat(&engine(Vec::new()));
        app.warming = None;
        begin(&mut app);
        let model = app.model().expect("a model").id.clone();
        assert!(shown(&app).is_none(), "a quick one says nothing");
        if let Some(warming) = &mut app.warming {
            warming.since -= SHOWN_AFTER;
        }
        assert!(screen(&app).contains("loading the model"), "{}", screen(&app));
        ended(&mut app, "another");
        assert!(app.warming.is_some());
        ended(&mut app, &model);
        assert!(!screen(&app).contains("loading the model"));
    }
}
