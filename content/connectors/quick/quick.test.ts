import { expect, test } from "bun:test";

import { FakeHttp, FakeSocket, connector, creds, refusal } from "../../../plugin-tests/connector.ts";
import * as quick from "./index.ts";

const ISSUER = "https://identitycenter.amazonaws.com/ssoins-1";
const TENANT = "https://qbs-cell1.dp.appintegrations.us-east-1.prod.plato.ai.aws.dev";

const answered = (nonce: string) => ({ nonce, account: "816885297016", issuerUrl: ISSUER, tenantUrl: TENANT, idcInstanceId: "ssoins-1", idcRegion: "us-east-1" });

const bodyOf = (http: FakeHttp, at: number) => JSON.parse(http.sent[at].body ?? "");

function signingIn() {
  const http = new FakeHttp()
    .once("POST", "/client/register", 200, { clientId: "cid", clientSecret: "secret" })
    .once("POST", "/token", 200, { accessToken: "at", refreshToken: "rt", expiresIn: 3600 });
  const account = connector(quick, { http });
  const begun = account.signIn("begin", { port: 7420 });
  const next = account.signIn("proceed", { authorization: begun, query: answered(begun.state) }).authorization;
  return { http, account, begun, next };
}

test("it answers questions as an assistant and signs in on its own port", () => {
  const account = connector(quick);
  expect(account.descriptor().actions.map((action: any) => action.name)).toEqual(["assistant.ask"]);
  expect(account.signIn("port")).toBe(18093);
});

test("the sign-in discovers the account, then registers and authorizes at its identity center", () => {
  const { http, account, begun, next } = signingIn();
  expect(begun.url).toStartWith("https://quick.aws.com/sn?qwSurface=desktop%3A");
  expect(begun.url).toEndWith("%3A18093%3A1.2.4759");
  const registered = bodyOf(http, 0);
  expect([registered.issuerUrl, registered.clientName]).toEqual([ISSUER, "AmazonQuick-Desktop"]);
  expect(registered.redirectUris).toEqual(["http://127.0.0.1:18093"]);
  expect(http.sent[0].headers?.["user-agent"]).toBe(account.ctx.config.oidc_user_agent);
  expect(next.url).toStartWith("https://oidc.us-east-1.amazonaws.com/authorize?");
  expect(next.url).toContain("client_id=cid");
  expect(next.url).toContain("code_challenge_method=S256");
  expect(next.redirect_uri).toBe("http://127.0.0.1:18093");
  const grant = account.signIn("exchange", { authorization: next, code: "code1" });
  expect([bodyOf(http, 1).code, bodyOf(http, 1).codeVerifier]).toEqual(["code1", next.verifier]);
  expect(JSON.parse(grant.access_token)).toEqual({ token: "at", tenant_url: TENANT, account: "816885297016" });
  expect(grant.refresh_token).toBe("rt");
});

test("an answer for another sign-in is refused before registering", () => {
  const account = connector(quick);
  const begun = account.signIn("begin", { port: 1 });
  const refused = refusal(() => account.signIn("proceed", { authorization: begun, query: answered("other") }));
  expect(refused.kind).toBe("auth");
  expect(account.host.http.sent).toEqual([]);
});

test("a refresh keeps the account and the refresh token", () => {
  const { account, next } = signingIn();
  const grant = account.signIn("exchange", { authorization: next, code: "code1" });
  const http = new FakeHttp().once("POST", "/token", 200, { accessToken: "at2", expiresIn: 3600 });
  const renewed = connector(quick, { http }).signIn("refresh", { grant });
  expect(JSON.parse(renewed.access_token).token).toBe("at2");
  expect(renewed.refresh_token).toBe("rt");
  expect(bodyOf(http, 0).grantType).toBe("refresh_token");
});

const bytes = (text: string): number[] => [...new TextEncoder().encode(text)];

const uint = (value: number, size: number): number[] => Array.from({ length: size }, (_, at) => (value >>> (8 * (size - 1 - at))) & 255);

const header = (name: string, value: string): number[] => [name.length, ...bytes(name), 7, ...uint(value.length, 2), ...bytes(value)];

function framed(event: unknown): { base64: string } {
  const payload = bytes(JSON.stringify({ payload: btoa(JSON.stringify(event)) }));
  const headers = [...header(":event-type", "rawOutputEvent"), ...header(":message-type", "event")];
  const total = 12 + headers.length + payload.length + 4;
  const message = [...uint(total, 4), ...uint(headers.length, 4), 0, 0, 0, 0, ...headers, ...payload, 0, 0, 0, 0];
  return { base64: btoa(String.fromCharCode(...message)) };
}

const said = (frame: any) => JSON.parse(atob(JSON.parse(frame.binary).payload.payload));

const held = creds(JSON.stringify({ token: "at", tenant_url: "http://cell.test", account: "1" }));

test("a question is answered with its sources on the thread asked", () => {
  const delta = (scope: string, text: string) => ({ type: "text_delta", scope, payload: { delta: text } });
  const socket = new FakeSocket([
    framed({ type: "session_established" }),
    framed({ type: "tool_call", payload: { tool_call_id: "t1", tool_name: "file_read", arguments: {} } }),
    framed(delta("task_lifecycle", "noise")),
    framed(delta("chat", "The launch is on Friday.")),
    framed(delta("chat", "\n<sources>\n[Launch plan](https://docs/plan)\n</sources>")),
    framed({ type: "turn_usage", scope: "chat", payload: { served_model_id: "us.acmeco.acme-haiku" } }),
    framed({ type: "message_complete", scope: "chat", payload: {} }),
  ]);
  const account = connector(quick, { socket });
  const asked = { question: "When is the launch?", context: "Project Atlas", thread: "th-1", mode: "fast" };
  expect(account.call("assistant.ask", asked, held)).toEqual({
    answer: "The launch is on Friday.",
    sources: [{ title: "Launch plan", url: "https://docs/plan" }],
    thread: "th-1",
    model: "us.acmeco.acme-haiku",
  });
  const { url, headers } = socket.opened[0];
  expect(url).toStartWith("ws://cell.test/streaming/quickwork-chat-bidirectional-stream?surfaceType=QUICK_WORK_DESKTOP_MAC&token=at&");
  expect(url).toEndWith("&channel=prod");
  expect(headers).toEqual({ "user-agent": account.ctx.config.chat_user_agent, origin: "file://" });
  const [connect, message, result] = socket.heard.map(said);
  expect(connect.type).toBe("session_connect");
  expect([message.payload.thread_id, message.payload.agent_mode]).toEqual(["th-1", "fast"]);
  expect(message.payload.text).toBe("<context>\nProject Atlas\n</context>\n\nWhen is the launch?");
  expect([result.type, result.payload.tool_call_id]).toEqual(["tool_result", "t1"]);
  expect(socket.closed).toBe(1);
});

test("an exhausted plan is told as a rate limit", () => {
  const socket = new FakeSocket([framed({ type: "error", payload: { error_code: "usage_limit", message: "out of credits" } })]);
  expect(refusal(() => connector(quick, { socket }).call("assistant.ask", { question: "hi" }, held)).kind).toBe("rate_limited");
});

test("it exports no labels, so no answer carries one", () => {
  expect("labels" in quick).toBe(false);
});
