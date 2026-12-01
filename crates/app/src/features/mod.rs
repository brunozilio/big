pub(crate) mod browser;
pub(crate) mod connectors;
pub mod context;
pub(crate) mod history;
pub(crate) mod memory;
pub(crate) mod pointers;
pub(crate) mod trace;

use domain::{PromptRequest, RunId};

use crate::features::context::{Context, Finish};

type Prepare = fn(&Context<'_>, RunId, PromptRequest) -> (PromptRequest, Option<Finish>);

const PREPARING: [Prepare; 4] = [pointers::prepare, memory::run::prepare, connectors::prepare, browser::prepare];

pub fn prepare(context: &Context<'_>, run: RunId, request: PromptRequest) -> (PromptRequest, Vec<Finish>) {
    let mut request = request;
    let mut finishes = Vec::new();
    for prepare in PREPARING {
        let (prepared, finish) = prepare(context, run, request);
        request = prepared;
        finishes.extend(finish);
    }
    (request, finishes)
}
