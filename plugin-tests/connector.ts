import { FakeHttp, FakeSocket, Host, type Options, contextOf } from "./host.ts";

export { FakeHttp, FakeSocket };

export type Creds = { connection: string; token: string; settings: Record<string, unknown> };

export const creds = (token: string, settings: Record<string, unknown> = {}): Creds => ({ connection: "c1", token, settings });

export type Connector = {
  host: Host;
  ctx: any;
  descriptor(): any;
  action(name: string): any;
  call(action: string, args?: Record<string, unknown>, given?: Creds): any;
  signIn(step: string, input?: Record<string, unknown>): any;
};

function configured(module: Record<string, any>, given: Record<string, unknown>): Record<string, unknown> {
  const applied = { ...given };
  for (const [name, field] of Object.entries<any>(module.config ?? {})) {
    if (applied[name] === undefined && field.default !== undefined) applied[name] = field.default;
  }
  return applied;
}

export function connector(module: Record<string, any>, options: Options = {}): Connector {
  const host = new Host(options);
  const ctx = contextOf(host, { config: configured(module, options.config ?? {}) });
  const loaded: Connector = {
    host,
    ctx,
    descriptor: () => module.provider({}, ctx),
    action: (name) => loaded.descriptor().actions.find((action: any) => action.name === name),
    call: (action, args = {}, given = creds("token")) => module.call({ action, args, creds: given, idempotencyKey: "k" }, ctx),
    signIn: (step, input = {}) => module.signIn[step]({ now: host.now, ...input }, ctx),
  };
  return loaded;
}

export function refusal(run: () => unknown): { kind: string; message: string } {
  try {
    run();
  } catch (error: any) {
    return { kind: error.class?.kind ?? "permanent", message: String(error.message) };
  }
  throw new Error("expected a refusal");
}

const ofKind = (kind: string, value: any): boolean => {
  if (kind === "integer") return Number.isInteger(value);
  if (kind === "array") return Array.isArray(value);
  if (kind === "object") return value !== null && typeof value === "object" && !Array.isArray(value);
  return kind === "" || typeof value === kind;
};

export function checkedCall(loaded: Connector, action: string, args: Record<string, unknown> = {}, given?: Creds): any {
  const answer = loaded.call(action, args, given);
  const schema = loaded.action(action).output_schema;
  for (const name of schema.required ?? []) {
    if (!ofKind(String(schema.properties?.[name]?.type ?? ""), answer?.[name])) throw new Error(`${action} answered a wrong ${name}`);
  }
  return answer;
}
