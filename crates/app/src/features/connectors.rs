use domain::label::SessionReads;
use domain::{PromptRequest, RunId};

use crate::ConnectorAsk;
use crate::features::context::{Context, Finish};

pub fn prepare(context: &Context<'_>, _run: RunId, mut request: PromptRequest) -> (PromptRequest, Option<Finish>) {
    let host = &mut request.host;
    let folder = &request.session.cwd;
    let server = context.services.connector_mcp.for_run(|| {
        let reads = host.credentials.reads.get_or_insert_with(|| SessionReads::of(&host.reads)).clone();
        ConnectorAsk { owner: host.owner.clone(), folder: folder.clone(), reads }
    });
    host.credentials.mcp.extend(server);
    (request, None)
}
