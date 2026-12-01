import { classOf, fail, missing, namingField, recalledField, setting, tokenField, unknownAction } from "sdk/connectors/index.ts";
import { mcp } from "sdk/connectors/contracts.ts";
import { enteredIdentity, identityFields, identitySettings } from "sdk/connectors/identity.ts";

export const identity = enteredIdentity;

export function provider() {
  return { schema_version: 2, key: "mcp", name: "Own server", capabilities: ["mcp"], auth: { kind: "loopback" }, actions: mcp() };
}

export function presentation() {
  return { description: "Own server", group: "own", group_label: "Own", button: "Connect", custom: true, account_description: "Own" };
}

function enteredUrl(ctx, fields) {
  const url = String(fields?.url ?? "").trim();
  if (url === "" || !ctx.net.safeEndpoint({ url })) throw new Error("Enter a safe address.");
  return url;
}

const serverOf = (state) => state?.server || fail("permanent", "no server was given");

export const signIn = {
  name: ({ state }) => state?.server || "mcp",
  fields: ({ language }) => [
    recalledField(tokenField("url", "Address", "", false)),
    namingField(tokenField("label", "Name", "", false)),
    ...identityFields(language),
  ],
  forFields: ({ fields }, ctx) => ({ state: { server: enteredUrl(ctx, fields), ...identitySettings(fields) } }),
  withoutSignIn({ state }, ctx) {
    try {
      ctx.mcp.connect({ url: serverOf(state), token: "" });
      return { access_token: "" };
    } catch (error) {
      if (classOf(error) === "auth") return null;
      throw error;
    }
  },
  begin: ({ state, port }, ctx) => ctx.oauth.mcp.begin({ server: serverOf(state), port }),
  exchange({ state, authorization, code, now }, ctx) {
    const server = serverOf(state);
    const grant = ctx.oauth.mcp.exchange({ server, authorization, code, now });
    return { ...grant, extra: { ...(grant.extra ?? {}), resource: server, ...identitySettings(state) } };
  },
  refresh({ state, grant, now }, ctx) {
    const server = grant?.extra?.resource || state?.server || fail("auth", "the sign-in lost its server");
    return ctx.oauth.mcp.refresh({ server, grant, now });
  },
};

const urlOf = (creds) => setting(creds, "url") ?? missing("url");

const tools = (ctx, creds) => ctx.mcp.tools({ url: urlOf(creds), token: creds.token });

export function call({ action, creds }, ctx) {
  return action === "mcp.tools" ? tools(ctx, creds).map((name) => ({ name })) : unknownAction(action);
}

export function accounts({ creds }, ctx) {
  const url = urlOf(creds);
  const found = tools(ctx, creds);
  const host = ctx.net.site({ url }) ?? url;
  return [{ id: url, label: setting(creds, "label") ?? host, settings: { url, ...identitySettings(creds.settings), shown: { tools: found.length, host } } }];
}
