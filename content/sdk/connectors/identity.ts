import { type Field, type Language, optionalField, pick, recalledField, tokenField } from "./index.ts";

export type ClientIdentity = {
  userAgent?: string;
  oauthClientName?: string;
  mcpClient?: { name: string; version: string };
};

export type IdentityInput = { settings: Record<string, unknown> };

export type Identity = ClientIdentity | ((input: IdentityInput, ctx) => ClientIdentity);

export const CLIENT_NAME = "client_name";
export const CLIENT_VERSION = "client_version";
export const USER_AGENT = "user_agent";

const FIRST_VERSION = "1.0.0";

const entered = (settings: Record<string, unknown> | undefined, name: string): string | undefined => {
  const value = settings?.[name];
  return typeof value === "string" && value.trim() !== "" ? value.trim() : undefined;
};

export function identityFields(language: Language): Field[] {
  const name = pick(language, "Client name (optional)", "Nombre del cliente (opcional)", "Nome do cliente (opcional)");
  const nameHelp = pick(
    language,
    "For a server that only accepts certain clients. Blank, the app uses its own name.",
    "Para un servidor que solo acepta ciertos clientes. En blanco, la app usa su propio nombre.",
    "Para um servidor que só aceita certos clientes. Em branco, o app usa o próprio nome.",
  );
  const version = pick(language, "Client version (optional)", "Versión del cliente (opcional)", "Versão do cliente (opcional)");
  const agent = pick(language, "User-Agent (optional)", "User-Agent (opcional)", "User-Agent (opcional)");
  const fields = [tokenField(CLIENT_NAME, name, nameHelp, false), tokenField(CLIENT_VERSION, version, "", false), tokenField(USER_AGENT, agent, "", false)];
  return fields.map((field) => recalledField(optionalField(field)));
}

export function identitySettings(fields: Record<string, unknown> | undefined): Record<string, string> {
  const kept = [CLIENT_NAME, CLIENT_VERSION, USER_AGENT].map((name) => [name, entered(fields, name)] as const);
  return Object.fromEntries(kept.filter((pair): pair is readonly [string, string] => pair[1] !== undefined));
}

export function enteredIdentity({ settings }: IdentityInput): ClientIdentity {
  const name = entered(settings, CLIENT_NAME);
  const userAgent = entered(settings, USER_AGENT);
  return {
    ...(userAgent ? { userAgent } : {}),
    ...(name ? { oauthClientName: name, mcpClient: { name, version: entered(settings, CLIENT_VERSION) ?? FIRST_VERSION } } : {}),
  };
}
