use domain::Effort;

use crate::model::TurnRequest;
use crate::transcript::Message;

pub fn request(model: &str) -> TurnRequest {
    TurnRequest {
        model: model.into(),
        system: "Help the user.".into(),
        messages: vec![Message::user("hello")],
        tools: Vec::new(),
        effort: Effort::High,
        max_tokens: 64000,
        intent: Default::default(),
    }
}
