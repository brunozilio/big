use super::cancellable_http::{self, Ask, STREAM_TIMEOUT};
use super::http::{Http, Outgoing, Response, stream_idle};
use super::{BoxFuture, CancellationToken, ModelError};

#[derive(Debug, Default, Clone, Copy)]
pub struct HereHttp;

impl Http for HereHttp {
    fn send<'a>(
        &'a self,
        out: Outgoing<'a>,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Response, ModelError>> {
        let ask = Ask { method: out.method, here: true, ..Ask::new(out.url, out.headers, out.body) };
        let ask = if out.streaming {
            Ask { idle: Some(stream_idle()), ..ask }
        } else {
            Ask { total: Some(STREAM_TIMEOUT), ..ask }
        };
        Box::pin(cancellable_http::fetch(ask, cancel))
    }

    fn post(&self, _url: &str, _headers: &[(String, String)], _body: &str) -> Result<Response, String> {
        Err("a process of this machine is asked only through send".into())
    }
}
