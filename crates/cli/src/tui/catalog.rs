use app::Model;

#[derive(Default)]
pub struct Catalog {
    pub models: Vec<Model>,
    pub skills: Option<Vec<(String, String)>>,
    pub agents: Vec<(String, String)>,
    pub loading: bool,
}

impl Catalog {
    pub fn skills(&self) -> &[(String, String)] {
        self.skills.as_deref().unwrap_or_default()
    }
}
