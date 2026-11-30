import { expect, test } from "bun:test";

import { FakeHttp, connector, creds, refusal } from "../../../plugin-tests/connector.ts";
import * as webhook from "./index.ts";

const EVENTS = [{ id: "e1" }, { id: "e2" }, { id: "e3" }];

test("events are posted as JSON Lines with the bearer and one key per batch", () => {
  const http = new FakeHttp().always("POST", "https://sink.test", 200);
  const sink = connector(webhook, { http, config: { batch: 2 } });
  const given = creds(" t ", { url: "https://sink.test/in" });
  expect(sink.call("audit.deliver", { events: EVENTS }, given)).toEqual({ ack: 2 });
  expect(http.sent[0].body).toBe('{"id":"e1"}\n{"id":"e2"}\n');
  expect(http.sent[0].headers).toEqual({ "content-type": "application/x-ndjson", "idempotency-key": "e1..e2", authorization: "Bearer t" });
});

test("no event sends nothing, and a sink without an address refuses", () => {
  const sink = connector(webhook);
  expect(sink.call("audit.deliver", { events: [] }, creds(""))).toEqual({ ack: 0 });
  expect(refusal(() => sink.call("audit.deliver", { events: EVENTS }, creds(""))).message).toContain("names no destination");
  expect(webhook.batchOf("x")).toBe(100);
});
