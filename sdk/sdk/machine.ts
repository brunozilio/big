export type Texts = string | { en: string; es?: string; "pt-BR"?: string };

export type InstallState = { state: "installed" | "installing" | "paused" | "absent" | "failed"; reason?: string };

export type Download = { url: string; sha256: string; archive: "gzip" | "zip" | "none"; to?: string | null; headers?: [string, string][]; bytes?: number | null };

export type RunStep = { command: string; args?: string[]; env?: Record<string, string> };

export type InstallStep = { download: Download } | { run: RunStep };

export type InstallStatus = InstallState & { program: string; received: number; total: number | null };

export type InstallListed = InstallState & { name: string; received: number; total: number | null; files: { path: string; bytes: number }[] };

export type InstallSaved = { text: string; secret: boolean; revision: string };

export type Install = {
  folder(): string;
  private(asked: { name: string }): string;
  list(): InstallListed[];
  status(asked: { name: string; program: string }): InstallStatus;
  run(asked: { name: string; program: string; steps: InstallStep[]; waitMs?: number }): InstallStatus;
  remove(asked: { name: string }): null;
  save(asked: { key: string; text: string; secret?: boolean; revision?: string }): { revision: string };
  saved(asked: { key: string }): InstallSaved | null;
  discard(asked: { key: string; revision?: string }): null;
  keys(): string[];
};

export type Message = { method: string; params?: any; notify?: boolean };

export type Answer = { result?: unknown; each?: string };

export type Keep = { method: string; by: string; most?: number };

export type Ready = { http: string; seconds?: number };

export type Launch = {
  command: string;
  args?: string[];
  env?: Record<string, string>;
  framing?: "content-length" | "lines";
  protocol?: "json-rpc";
  opening?: Message[];
  closing?: Message[];
  answers?: Record<string, Answer>;
  keep?: Keep[];
  idleSeconds?: number;
  coolsUnderPressure?: boolean;
  retrySeconds?: number;
  port?: boolean;
  ready?: Ready;
};

export type Start = Launch & { key: string; waitMs?: number };

export type AgentStart = Start & { cwd: string; shared?: boolean };

export type Started = { state: "running" | "starting"; started?: boolean; port?: number | null };

export type AgentStarted = Started & { opened?: any[] };

export type ProcessState = "running" | "starting" | "failed" | "absent";

export type ProcessListed = { key: string; state: ProcessState; busy: boolean; unusedMs: number | null; port: number | null };

export type Stop = { key: string; unusedMs?: number; waitMs?: number };

export type ProviderProcess = {
  which(asked: string | { command: string }): string | null;
  start(asked: Start): Started;
  status(asked: { key: string }): ProcessState;
  stop(asked: Stop): boolean;
  output(asked: { key: string }): string;
  list(): ProcessListed[];
};

export type Replied = { result?: any; error?: { code: number | null; message: string }; failed?: string; busy?: boolean };

export type AgentProcess = Omit<ProviderProcess, "start"> & {
  start(asked: AgentStart): AgentStarted;
  request(asked: { key: string; method: string; params?: unknown; waitMs?: number }): Replied;
  notify(asked: { key: string; method: string; params?: unknown }): null;
  waitFor<T = any>(asked: { key: string; method: string; match?: Record<string, unknown>; atLeast?: Record<string, number>; waitMs?: number }): T | null;
  kept<T = any>(asked: { key: string; method: string }): T[];
  forget(asked: { key: string; method: string; value: unknown }): null;
  state<T = any>(asked: { key: string }): T | null;
  setState(asked: { key: string; value: unknown }): null;
  next(asked: { key: string; name: string }): number;
};

export type AgentMachine = { process: AgentProcess; install: Install };

export type ProviderMachine = { process: ProviderProcess; install: Install };

export type InstallEffect = { install: { name: string; what: Texts; unless?: { commands?: string[]; files?: string[] } } };

export type UninstallEffect = { uninstall: { name: string; what?: Texts } };

export type PluginSpec = {
  name: string;
  tools?: string[];
  afterWrite?: { timeoutSeconds?: number };
};

export type FollowingRun = { command: string; folder?: string; env?: Record<string, string> };

export type AfterWrite = string | null | { note?: string | null; run?: FollowingRun | null };

type Names<T> = Record<keyof T, true>;
type Every<T> = T extends unknown ? keyof T : never;

export const surface = {
  install: { folder: true, private: true, list: true, status: true, run: true, remove: true, save: true, saved: true, discard: true, keys: true } satisfies Names<Install>,
  providerProcess: { which: true, start: true, status: true, stop: true, output: true, list: true } satisfies Names<ProviderProcess>,
  agentProcess: {
    which: true,
    start: true,
    status: true,
    stop: true,
    output: true,
    list: true,
    request: true,
    notify: true,
    waitFor: true,
    kept: true,
    forget: true,
    state: true,
    setState: true,
    next: true,
  } satisfies Names<AgentProcess>,
  start: {
    key: true,
    shared: true,
    waitMs: true,
    command: true,
    args: true,
    env: true,
    cwd: true,
    framing: true,
    protocol: true,
    opening: true,
    closing: true,
    answers: true,
    keep: true,
    idleSeconds: true,
    coolsUnderPressure: true,
    retrySeconds: true,
    port: true,
    ready: true,
  } satisfies Names<AgentStart>,
  message: { method: true, params: true, notify: true } satisfies Names<Message>,
  answer: { result: true, each: true } satisfies Names<Answer>,
  keep: { method: true, by: true, most: true } satisfies Names<Keep>,
  ready: { http: true, seconds: true } satisfies Names<Ready>,
  framing: { "content-length": true, lines: true } satisfies Record<NonNullable<Launch["framing"]>, true>,
  protocol: { "json-rpc": true } satisfies Record<NonNullable<Launch["protocol"]>, true>,
  step: { download: true, run: true } satisfies Record<Every<InstallStep>, true>,
  download: { url: true, sha256: true, archive: true, to: true, headers: true, bytes: true } satisfies Names<Download>,
  archive: { gzip: true, zip: true, none: true } satisfies Record<Download["archive"], true>,
  run: { command: true, args: true, env: true } satisfies Names<RunStep>,
  installState: { installed: true, installing: true, paused: true, absent: true, failed: true } satisfies Record<InstallState["state"], true>,
  installStatus: { state: true, reason: true, program: true, received: true, total: true } satisfies Names<InstallStatus>,
  installListed: { state: true, reason: true, name: true, received: true, total: true, files: true } satisfies Names<InstallListed>,
  processState: { running: true, starting: true, failed: true, absent: true } satisfies Record<ProcessState, true>,
  processListed: { key: true, state: true, busy: true, unusedMs: true, port: true } satisfies Names<ProcessListed>,
  started: { state: true, started: true, port: true } satisfies Names<Started>,
  agentStarted: { state: true, started: true, opened: true, port: true } satisfies Names<AgentStarted>,
  installEffect: { name: true, what: true, unless: true } satisfies Names<InstallEffect["install"]>,
  uninstallEffect: { name: true, what: true } satisfies Names<UninstallEffect["uninstall"]>,
};
