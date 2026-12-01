export type Request = { method?: string; url: string; headers?: Record<string, string>; body?: string };

type Route = { method: string; part: string; status: number; body: string; repeat: boolean };

const methodOf = (request: Request): string => (request.method ?? "GET").toUpperCase();

const textOf = (body: unknown): string => (typeof body === "string" ? body : JSON.stringify(body));

export class FakeHttp {
  private routes: Route[] = [];
  readonly sent: Request[] = [];

  once(method: string, part: string, status: number, body: unknown = ""): FakeHttp {
    this.routes.push({ method, part, status, body: textOf(body), repeat: false });
    return this;
  }

  always(method: string, part: string, status: number, body: unknown = ""): FakeHttp {
    this.routes.push({ method, part, status, body: textOf(body), repeat: true });
    return this;
  }

  handle(request: Request): unknown {
    this.sent.push(request);
    const method = methodOf(request);
    const found = this.routes.findIndex((route) => route.method === method && request.url.includes(route.part));
    if (found === -1) return { failed: { class: { kind: "permanent" }, message: `no fake answer for ${method} ${request.url}` } };
    const route = this.routes[found];
    if (!route.repeat) this.routes.splice(found, 1);
    return { status: route.status, headers: {}, body: route.body };
  }
}

type Frame = { text?: string; binary?: string; base64?: string };

export class FakeSocket {
  readonly opened: { url: string; headers: Record<string, string> }[] = [];
  readonly heard: Frame[] = [];
  closed = 0;

  constructor(private readonly answers: { text?: string; base64?: string }[] = []) {}

  handle(step: string, args: any): unknown {
    if (step === "open") {
      this.opened.push(args);
      return { status: 101, socket: this.opened.length };
    }
    if (step === "send") {
      this.heard.push(...args.frames);
      return null;
    }
    if (step === "receive") return this.answers.shift() ?? { closed: true };
    if (step === "close") {
      this.closed += 1;
      return null;
    }
    throw new Error(`no socket.${step}`);
  }
}

function bytesOf(data: string, encoding = "text"): Buffer {
  if (encoding === "text") return Buffer.from(data ?? "", "utf8");
  if (encoding === "base64" || encoding === "base64url" || encoding === "hex") return Buffer.from(data ?? "", encoding);
  throw new Error(`no encoding is called ${encoding}`);
}

function shownAs(bytes: Buffer, encoding = "hex"): string {
  if (encoding === "text") return bytes.toString("utf8");
  if (encoding === "base64" || encoding === "base64url" || encoding === "hex") return bytes.toString(encoding);
  throw new Error(`no encoding is called ${encoding}`);
}

export type Options = {
  http?: FakeHttp;
  socket?: FakeSocket;
  oauth?: (name: string, args: any) => unknown;
  config?: Record<string, unknown>;
  now?: number;
};

export class Host {
  readonly http: FakeHttp;
  readonly memory = new Map<string, unknown>();
  readonly now: number;

  constructor(private readonly options: Options) {
    this.http = options.http ?? new FakeHttp();
    this.now = options.now ?? 1000;
  }

  call(name: string, args: any): unknown {
    if (name === "http") return this.http.handle(args);
    if (name.startsWith("socket.") && this.options.socket) return this.options.socket.handle(name.slice("socket.".length), args);
    if (name.startsWith("oauth.") && this.options.oauth) return this.options.oauth(name, args);
    switch (name) {
      case "log":
        return null;
      case "crypto.random":
        return shownAs(Buffer.from(crypto.getRandomValues(new Uint8Array(Number(args.bytes ?? 32)))), args.output);
      case "crypto.sha256":
        return new Bun.CryptoHasher("sha256").update(String(args.data)).digest(args.output ?? "hex");
      case "encoding.convert":
        return shownAs(bytesOf(args.data, args.from), args.to);
      case "clock.now":
        return this.now;
      case "clock.millis":
        return this.now * 1000;
      case "memory.get":
        return this.memory.get(String(args.name)) ?? null;
      case "memory.set":
        this.memory.set(String(args.name), structuredClone(args.value));
        return null;
      case "memory.swap": {
        const kept = this.memory.get(String(args.name)) ?? null;
        if (!Bun.deepEquals(kept, args.seen ?? null)) return false;
        this.memory.set(String(args.name), structuredClone(args.value));
        return true;
      }
      default:
        throw new Error(`the test host offers no ${name}`);
    }
  }
}

function space(host: Host, name: string): any {
  const run = (...args: unknown[]) => host.call(name, args[0] ?? {});
  return new Proxy(run, { get: (target, key) => (typeof key === "string" ? space(host, `${name}.${key}`) : (target as any)[key]) });
}

export function contextOf(host: Host, data: Record<string, unknown>): any {
  const base: Record<string, unknown> = { ...data, call: (name: string, value: unknown) => host.call(name, value) };
  return new Proxy(base, { get: (target, key) => (key in target ? target[key as string] : space(host, String(key))) });
}
