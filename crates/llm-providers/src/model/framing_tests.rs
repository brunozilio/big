use serde_json::{Value, json};

use super::*;

fn all(body: Body, framing: Framing, cancel: &CancellationToken) -> Result<Vec<Value>, ModelError> {
    platform::runtime::block_on(async {
        let mut framed = Framed::new(body, framing);
        let mut events = Vec::new();
        while let Some(event) = framed.next(cancel).await? {
            events.push(event);
        }
        Ok(events)
    })
    .unwrap_or_else(|error| Err(ModelError::Network(error.to_string())))
}

fn read(text: &[u8], framing: Framing) -> Result<Vec<Value>, ModelError> {
    all(Body::from(text.to_vec()), framing, &CancellationToken::new())
}

#[test]
fn sse_events_keep_their_names_and_joined_data() {
    let text = b"event: start\ndata: {\"a\":1}\n\n: comment\ndata: one\ndata: two\n\ndata: last";
    let events = read(text, Framing::Sse);
    assert_eq!(
        events,
        Ok(vec![
            json!({ "event": "start", "data": "{\"a\":1}" }),
            json!({ "event": "", "data": "one\ntwo" }),
            json!({ "event": "", "data": "last" }),
        ])
    );
}

#[test]
fn ndjson_lines_are_values_and_a_bad_line_is_an_error() {
    assert_eq!(read(b"{\"a\":1}\n\n[2]\n", Framing::Ndjson), Ok(vec![json!({ "a": 1 }), json!([2])]));
    assert!(read(b"{\"a\":1}\nnot json\n", Framing::Ndjson).is_err());
}

#[test]
fn binary_frames_carry_headers_and_payload() {
    let mut bytes = binary::encode(&[(":event-type", "first")], "{\"a\":1}");
    bytes.extend(binary::encode(&[(":event-type", "second")], "two"));
    let events = read(&bytes, Framing::Binary).unwrap_or_default();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0], json!({ "headers": { ":event-type": "first" }, "payload": "{\"a\":1}" }));
    assert_eq!(events[1]["payload"], "two");
}

fn batches(text: &[u8], framing: Framing, split: usize) -> Vec<usize> {
    let (sender, receiver) = tokio::sync::mpsc::channel(4);
    let _ = sender.try_send(Ok(text[..split].to_vec()));
    let _ = sender.try_send(Ok(text[split..].to_vec()));
    drop(sender);
    platform::runtime::block_on(async {
        let mut framed = Framed::new(Body::chunks(receiver), framing);
        let never = CancellationToken::new();
        let mut sizes = Vec::new();
        loop {
            let batch = framed.batch(3, &never).await.unwrap_or_default();
            if batch.is_empty() {
                return sizes;
            }
            sizes.push(batch.len());
        }
    })
    .unwrap_or_default()
}

#[test]
fn a_batch_takes_the_frames_already_there_and_never_waits_for_more() {
    let sse = b"data: 1\n\ndata: 2\n\ndata: 3\n\ndata: 4\n\ndata: 5\n\ndata: 6";
    assert_eq!(batches(sse, Framing::Sse, 33), vec![3, 2, 1], "at most three; the cut frame waits for its bytes");
    let lines = b"{\"a\":1}\n\n{\"a\":2}\n{\"a\":3}\n{\"a\":4}";
    assert_eq!(batches(lines, Framing::Ndjson, 17), vec![2, 1, 1]);
    let mut frames = binary::encode(&[], "1");
    frames.extend(binary::encode(&[], "2"));
    let split = frames.len() - 2;
    frames.extend(binary::encode(&[], "3"));
    assert_eq!(batches(&frames, Framing::Binary, split), vec![1, 2]);
}

#[test]
fn raw_text_never_splits_a_character() {
    let (sender, receiver) = tokio::sync::mpsc::channel(4);
    let bytes = "olá".as_bytes();
    let pieces = [bytes[..3].to_vec(), bytes[3..].to_vec()];
    for piece in pieces {
        let _ = sender.try_send(Ok(piece));
    }
    drop(sender);
    let events = all(Body::chunks(receiver), Framing::Raw, &CancellationToken::new());
    assert_eq!(events, Ok(vec![json!("ol"), json!("á")]));
}

#[test]
fn a_cancelled_stream_stops() {
    let cancel = CancellationToken::new();
    cancel.cancel();
    assert_eq!(all(Body::from("data: x\n\n"), Framing::Sse, &cancel), Err(ModelError::Cancelled));
}

#[test]
fn framings_are_named() {
    assert_eq!(Framing::named("binary"), Ok(Framing::Binary));
    assert!(Framing::named("aws-eventstream").is_err());
    assert!(Framing::named("xml").is_err());
}
