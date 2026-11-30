import { expect, test } from "bun:test";

import { FakeHttp, connector, creds } from "../../../plugin-tests/connector.ts";
import * as microsoft from "./index.ts";

test("signing in asks the host for the graph authorize endpoint and exchanges the code for a grant", () => {
  const asked: [string, any][] = [];
  const oauth = (name: string, args: any) => {
    asked.push([name, args]);
    return { access_token: "at", refresh_token: "rt" };
  };
  const account = connector(microsoft, { oauth });
  expect(account.descriptor().auth.kind).toBe("loopback");
  account.signIn("begin", { port: 4321 });
  const [begun, with_] = asked[0];
  expect(begun).toBe("oauth.code.begin");
  expect(with_.authorize_url).toBe("https://login.microsoftonline.com/common/oauth2/v2.0/authorize");
  expect(with_.port).toBe(4321);
  expect(with_.scopes).toContain("offline_access");
  const grant = account.signIn("exchange", { authorization: { state: "s" }, code: "c1" });
  expect(grant.refresh_token).toBe("rt");
  expect(asked[1][0]).toBe("oauth.code.exchange");
  expect(asked[1][1].token_url).toEndWith("/oauth2/v2.0/token");
  expect(asked[1][1].code).toBe("c1");
});

test("an email action reaches the graph messages endpoint", () => {
  const message = { id: "m1", subject: "Hi", from: { emailAddress: { address: "a@b.com" } }, receivedDateTime: "2026-01-01T00:00:00Z", isRead: false };
  const http = new FakeHttp().always("GET", "/me/messages", 200, { value: [message] });
  const listed = connector(microsoft, { http }).call("email.list_messages", { limit: 5 }, creds("at"));
  expect([listed[0].ref, listed[0].from]).toEqual(["m1", "a@b.com"]);
  expect(http.sent[0].url).toContain("https://graph.microsoft.com/v1.0/me/messages");
});

test("what reaches other people is declared as sent outside", () => {
  const actions = connector(microsoft).descriptor().actions;
  const sent = actions.filter((action: any) => action.name.startsWith("email.") && action.effects.includes("send-external"));
  expect(sent.map((action: any) => action.name).sort()).toEqual(["email.create_event", "email.reply", "email.send"]);
});
