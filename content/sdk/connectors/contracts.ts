export type Schema = Record<string, unknown>;

export type Effect = "read" | "write" | "send-external" | "money" | "pii" | "legal" | "destructive" | "memory" | "consumes-budget";

export type Risk = "low" | "medium" | "high";

export type Reversible = boolean | "compensate";

export type Visibility = "model" | "host";

export type Permission = { default: "ask" | "deny"; alwaysAsk: boolean };

export type Trust = "user-authored" | "external" | "system";

export type Labels = (read: { action: string; result: unknown }) => string | null | undefined;

export type Operation = { id: string; version?: number | string; friendlyName?: string };

export type Profile = {
  effects: Effect[];
  risk: Risk;
  reversible: Reversible;
  untrusted: boolean;
  sensitive: boolean;
  recipients?: string[];
  freeText?: string[];
  visibility?: Visibility;
  permission?: Permission;
  trust?: Trust;
  outputLevel?: string;
  maxInputLevel?: string;
  operation?: Operation;
};

export type Action = {
  name: string;
  input_schema: Schema;
  output_schema: Schema;
  writes: boolean;
  idempotent: "native" | "lookup";
  description?: string;
  secret?: boolean;
  secretFields?: string[];
  reference?: Reference;
  label?: string;
} & Profile;

export type Reference = { kind: string; subject: string; state?: string; url?: string; done?: string | boolean };

export const referencing = (action: Action, reference: Reference): Action => ({ ...action, reference });

export const labelled = (actions: Action[], labels: Record<string, string>): Action[] =>
  actions.map((action) => (labels[action.name] ? { ...action, label: labels[action.name] } : action));

export type Offers = { capabilities?: string[]; actions?: Action[] };

export const offering = <T extends object>(way: T, capabilities: string[], actions: Action[]): T & Offers => ({ ...way, capabilities, actions });

export const looks = (untrusted = false, sensitive = false, more: Effect[] = []): Profile => ({
  effects: ["read", ...more],
  risk: "low",
  reversible: true,
  untrusted,
  sensitive,
});

export const alters = (risk: Risk, reversible: Reversible, more: Partial<Profile> = {}): Profile => ({
  effects: ["write"],
  risk,
  reversible,
  untrusted: false,
  sensitive: false,
  ...more,
});

const ALWAYS_ASK: Permission = { default: "ask", alwaysAsk: true };

const PROFILES: Record<string, Profile> = {
  "code.repos": looks(),
  "code.branches": looks(),
  "code.git_credentials": { ...looks(false, true), visibility: "host" },
  "mcp.tools": looks(true),
  "email.list_messages": { ...looks(true, true, ["pii"]), outputLevel: "internal" },
  "email.message": { ...looks(true, true, ["pii"]), outputLevel: "internal" },
  "email.send": alters("high", false, { effects: ["send-external", "pii"], sensitive: true, recipients: ["to", "cc"], freeText: ["subject", "body"], permission: ALWAYS_ASK, maxInputLevel: "internal" }),
  "email.reply": alters("high", false, { effects: ["send-external", "pii"], sensitive: true, freeText: ["body"], permission: ALWAYS_ASK, maxInputLevel: "internal" }),
  "email.list_events": { ...looks(true, true, ["pii"]), outputLevel: "internal" },
  "email.create_event": alters("medium", "compensate", { effects: ["write", "send-external", "pii"], sensitive: true, recipients: ["attendees"], freeText: ["subject", "body"], maxInputLevel: "internal" }),
  "files.list": looks(false, true),
  "files.search": looks(true, true),
  "files.download": { ...looks(true, true), outputLevel: "confidential" },
  "files.sites": looks(),
  "messaging.list_chats": looks(false, true, ["pii"]),
  "messaging.list_messages": { ...looks(true, true, ["pii"]), outputLevel: "internal" },
  "messaging.send_message": alters("medium", "compensate", { recipients: ["chat"], freeText: ["text"], maxInputLevel: "internal" }),
  "design.frame": looks(true),
  "assistant.ask": { ...looks(true, false, ["consumes-budget"]), freeText: ["question", "context"] },
  "audit.deliver": { ...alters("low", true, { effects: ["send-external"] }), visibility: "host" },
};

export const CONNECTOR_SCHEMA = 2;

const legacy = (writes: boolean): Profile =>
  writes ? alters("medium", false, { untrusted: true, sensitive: true }) : looks(true, true);

export function migrated(manifest: { schema_version?: number; actions?: Partial<Action>[] }) {
  if (!manifest || typeof manifest !== "object" || (manifest.schema_version ?? 0) >= CONNECTOR_SCHEMA) return manifest;
  const actions = (manifest.actions ?? []).map((action) => {
    if (!action || typeof action !== "object" || action.effects !== undefined) return action;
    const hidden = action.secret === true ? { visibility: "host" as Visibility } : {};
    return { ...legacy(action.writes === true), ...hidden, ...action };
  });
  return { ...manifest, actions };
}


export type Fields = [string, string | string[]][];

export function object(required: Fields, optional: Fields = []): Schema {
  const properties: Record<string, Schema> = {};
  for (const [name, type] of [...required, ...optional]) properties[name] = { type };
  return { type: "object", properties, required: required.map(([name]) => name) };
}

export const list = (): Schema => ({ type: "array" });
export const listOf = (items: Schema): Schema => ({ type: "array", items });

const DESCRIPTIONS: Record<string, string> = {
  "code.repos": "List the repositories the connection can see, optionally matching a query.",
  "code.branches": "List a repository's branches.",
  "code.git_credentials": "Give git credentials for a repository address.",
  "mcp.tools": "List the tools the connected MCP server offers.",
  "email.list_messages": "List email messages in a folder, optionally matching a query.",
  "email.message": "Read one email message.",
  "email.send": "Send an email.",
  "email.reply": "Reply to an email message.",
  "email.list_events": "List calendar events between two moments.",
  "email.create_event": "Create a calendar event.",
  "files.list": "List the files in a folder.",
  "files.search": "Search files by text.",
  "files.download": "Read a file's content.",
  "files.sites": "List the sites whose files the connection can reach.",
  "messaging.list_chats": "List the chats the person is in.",
  "messaging.list_messages": "List the latest messages of a chat.",
  "messaging.send_message": "Send a message to a chat.",
  "design.frame": "Read a design frame by its link.",
  "assistant.ask": "Ask the connected assistant a question.",
  "audit.deliver": "Deliver audit events, oldest first, and answer how many were taken.",
};

type Plain = Omit<Action, keyof Profile>;

const friendly = (name: string): string => {
  const words = name.slice(name.indexOf(".") + 1).replaceAll("_", " ");
  return words.charAt(0).toUpperCase() + words.slice(1);
};

export const operationOf = (name: string, given?: Operation): Operation => ({
  id: name,
  version: 1,
  friendlyName: friendly(name),
  ...given,
});

function described(action: Plain, given?: Profile): Action {
  const description = action.description ?? DESCRIPTIONS[action.name];
  const shown = description ? { ...action, description } : action;
  const found = given ?? PROFILES[action.name];
  if (!found) throw new TypeError(`${action.name} declares no profile: effects, risk, reversible, untrusted and sensitive`);
  const profile = { ...found, operation: operationOf(action.name, found.operation) };
  return profile.visibility === "host" ? { ...shown, ...profile, secret: true } : { ...shown, ...profile };
}

export const read = (name: string, input: Schema, output: Schema, profile?: Profile): Action =>
  described({ name, input_schema: input, output_schema: output, writes: false, idempotent: "native" }, profile);

export const write = (name: string, input: Schema, output: Schema, idempotent: "native" | "lookup", profile?: Profile): Action =>
  described({ name, input_schema: input, output_schema: output, writes: true, idempotent }, profile);

export function code(): Action[] {
  const repo = object([["id", "string"], ["ref", "string"], ["name", "string"]], [["url", "string"], ["default_branch", "string"], ["private", "boolean"]]);
  return [
    read("code.repos", object([], [["query", "string"]]), listOf(repo)),
    read("code.branches", object([], [["repo", "string"]]), listOf(object([["name", "string"]], [["default", "boolean"]]))),
    read("code.git_credentials", object([["url", "string"]]), object([["username", "string"], ["password", "string"]])),
  ];
}

export function declaring(profiles: Record<string, Profile>, descriptions: Record<string, string> = {}) {
  const told = (action: Action): Action => (action.description || !descriptions[action.name] ? action : { ...action, description: descriptions[action.name] });
  return {
    read: (name: string, input: Schema, output: Schema): Action => told(read(name, input, output, profiles[name])),
    write: (name: string, input: Schema, output: Schema, idempotent: "native" | "lookup"): Action => told(write(name, input, output, idempotent, profiles[name])),
  };
}

export type AuditAck = { ack: number; rejected?: number };

export function audit(): Action[] {
  return [write("audit.deliver", object([["events", "array"]]), object([["ack", "integer"]], [["rejected", "integer"]]), "native")];
}

export function mcp(): Action[] {
  return [read("mcp.tools", object([]), list())];
}

export function email(): Action[] {
  const message = object(
    [["ref", "string"], ["subject", "string"], ["from", "string"], ["received", "string"]],
    [["to", "array"], ["preview", "string"], ["body", "string"], ["unread", "boolean"], ["url", "string"]],
  );
  const event = object(
    [["ref", "string"], ["subject", "string"], ["start", "string"], ["end", "string"]],
    [["location", "string"], ["organizer", "string"], ["attendees", "array"], ["online", "string"], ["url", "string"]],
  );
  const draft = object([["to", "array"], ["subject", "string"], ["body", "string"]], [["cc", "array"], ["html", "boolean"]]);
  const newEvent = object(
    [["subject", "string"], ["start", "string"], ["end", "string"]],
    [["attendees", "array"], ["location", "string"], ["body", "string"], ["online", "boolean"]],
  );
  return [
    read("email.list_messages", object([], [["folder", "string"], ["query", "string"], ["limit", "integer"], ["unread", "boolean"]]), listOf(message)),
    read("email.message", object([["message", "string"]]), message),
    write("email.send", draft, object([["sent", "boolean"]], [["ref", "string"]]), "native"),
    write("email.reply", object([["message", "string"], ["body", "string"]], [["all", "boolean"], ["html", "boolean"]]), object([["sent", "boolean"]]), "native"),
    read("email.list_events", object([], [["from", "string"], ["to", "string"], ["limit", "integer"]]), listOf(event)),
    write("email.create_event", newEvent, object([["ref", "string"]], [["url", "string"], ["online", "string"], ["created", "boolean"]]), "lookup"),
  ];
}

export function files(): Action[] {
  const item = object(
    [["ref", "string"], ["name", "string"], ["kind", "string"]],
    [["size", "integer"], ["modified", "string"], ["url", "string"], ["path", "string"], ["mime", "string"]],
  );
  return [
    read("files.list", object([], [["folder", "string"], ["drive", "string"], ["limit", "integer"]]), listOf(item)),
    read("files.search", object([["query", "string"]], [["drive", "string"], ["limit", "integer"]]), listOf(item)),
    read("files.download", object([["file", "string"]], [["drive", "string"]]), object([["name", "string"], ["mime", "string"]], [["text", "string"], ["base64", "string"], ["truncated", "boolean"]])),
    read("files.sites", object([], [["query", "string"]]), listOf(object([["ref", "string"], ["name", "string"]], [["url", "string"], ["host", "string"]]))),
  ];
}

export function messaging(): Action[] {
  const chat = object([["ref", "string"], ["kind", "string"]], [["topic", "string"], ["members", "array"], ["updated", "string"], ["url", "string"]]);
  const message = object([["ref", "string"], ["from", "string"], ["sent", "string"]], [["text", "string"], ["url", "string"]]);
  return [
    read("messaging.list_chats", object([], [["limit", "integer"]]), listOf(chat)),
    read("messaging.list_messages", object([["chat", "string"]], [["limit", "integer"]]), listOf(message)),
    write("messaging.send_message", object([["chat", "string"], ["text", "string"]], [["html", "boolean"]]), object([["sent", "boolean"]], [["ref", "string"]]), "native"),
  ];
}

export function design(): Action[] {
  const frame = object(
    [["ref", "string"], ["name", "string"]],
    [
      ["file", "string"],
      ["url", "string"],
      ["texts", "array"],
      ["outline", "string"],
      ["image", ["string", "null"]],
      ["picture", ["object", "null"]],
    ],
  );
  return [read("design.frame", object([["url", "string"]]), frame)];
}

export function assistant(): Action[] {
  const asked = object([["question", "string"]], [["context", "string"], ["thread", "string"], ["mode", "string"]]);
  const answered = object([["answer", "string"], ["thread", "string"], ["sources", "array"]], [["model", "string"]]);
  return [read("assistant.ask", asked, answered)];
}

export function gitHosts(): string[] {
  const CATALOGS: Record<string, () => Action[]> = { code, audit, mcp, email, files, messaging, design, assistant };
  const offers = ([capability, listed]: [string, () => Action[]]) => listed().some((action) => action.name === `${capability}.git_credentials`);
  return Object.entries(CATALOGS).filter(offers).map(([capability]) => capability);
}

export type BindingScope = "application" | "repository";

export type BindingField = { key: string; label: string; required?: boolean; skippable?: boolean };

export type BindingEach = { key: string; label: string; fields: BindingField[] };

export type BindingShape = { multiple?: boolean; fields?: BindingField[]; each?: BindingEach; section?: string; order?: number; suggests?: boolean; summary?: BindingSummary };

export type BindingSummary = { parts: string[]; separator: string };

export type BindingSpec = { capability: string; scope: BindingScope; label: string } & BindingShape;

export const SUMMARY_SEPARATOR = " · ";

export function placeholder(key: string): string {
  return `{${key}}`;
}

export function summaryOf(keys: string[], separator = SUMMARY_SEPARATOR): BindingSummary {
  return { parts: keys.map((key, i) => (i === 0 ? placeholder(key) : `${separator}${placeholder(key)}`)), separator };
}

function defaultSummary(shape: BindingShape): BindingSummary {
  if (shape.each) return summaryOf([shape.each.key]);
  if (shape.fields && shape.fields.length > 0) return summaryOf(shape.fields.map((field) => field.key));
  return summaryOf(["label"]);
}

export function binding(capability: string, scope: BindingScope, label: string, shape: BindingShape = {}): BindingSpec {
  return { capability, scope, label, ...shape, summary: shape.summary ?? defaultSummary(shape) };
}

export function bindingField(key: string, label: string, required = false, skippable = false): BindingField {
  return skippable ? { key, label, required, skippable } : { key, label, required };
}

export function options(capability: string): Action {
  const option = object([["value", "string"], ["label", "string"]], [["detail", "string"]]);
  const action = read(`${capability}.options`, object([], [["query", "string"], ["field", "string"], ["chosen", "object"], ["names", "array"], ["page", "integer"]]), listOf(option), looks());
  return { ...action, description: `List the choices for a ${capability} field, optionally matching a query.` };
}

export type LeaseCallback = { url: string; command: string };

export type LeaseAsked = { binding?: string; profiles?: Record<string, { value: string; label?: string }>[]; environment?: string; callback: LeaseCallback };

export type Lease = { env?: Record<string, string>; files?: Record<string, string>; callback?: boolean };

export type LeaseAnswer = { body: string; type?: string };

export function lease(capability: string): Action[] {
  const bound: Fields = [["binding", "string"], ["profiles", "array"], ["environment", "string"]];
  const asked = object([["callback", "object"]], bound);
  const declared = object([], [["env", "object"], ["files", "object"], ["callback", "boolean"]]);
  const answer = object([["body", "string"]], [["type", "string"]]);
  const host: Profile = { ...looks(false, true), visibility: "host" };
  const open = read(`${capability}.lease`, asked, declared, host);
  const answering = read(`${capability}.lease_callback`, object([], [...bound, ["callback", "object"]]), answer, host);
  return [
    { ...open, description: `Declare the variables and private files an agent step gets from this ${capability} connection; {file:<name>} in a variable is the path of that file, and callback.command prints what the callback answers.` },
    { ...answering, description: `Answer the ${capability} lease's callback while the agent runs.` },
  ];
}

export type Option = { value: string; label: string };

export function namesOf(args: Record<string, unknown> | undefined): string[] {
  const given = Array.isArray(args?.names) ? args.names : [];
  const names = given.filter((name): name is string => typeof name === "string").map((name) => name.trim()).filter(Boolean);
  return [...new Set(names)];
}

export function plainName(text: string): string {
  return text.toLowerCase().replace(/[^\p{L}\p{N}]/gu, "");
}

export function bestMatch<T extends Option>(options: T[], names: string[], piecesOf: (option: T) => string[] = (option) => [option.value, option.label]): T[] {
  for (const name of names.map(plainName).filter(Boolean)) {
    const found = options.find((option) => piecesOf(option).some((piece) => plainName(piece) === name));
    if (found) return [found];
  }
  return [];
}

export function suggestBy<T extends Option>(names: string[], search: (query: string) => T[], piecesOf?: (option: T) => string[]): T[] {
  for (const query of names) {
    const found = bestMatch(search(query), names, piecesOf);
    if (found.length > 0) return found;
  }
  return [];
}

export function projectOptions(found: unknown): { value: string; label: string }[] {
  const listed = Array.isArray(found) ? found : [];
  return listed
    .map((project) => ({ key: String(project?.key ?? ""), name: String(project?.name ?? "") }))
    .filter((project) => project.key !== "")
    .map((project) => ({ value: project.key, label: project.name || project.key }));
}
