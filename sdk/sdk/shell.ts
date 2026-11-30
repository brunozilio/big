export type ShellRepeats = { what: string; heading: string; place: string };

export type ShellFilter = { name: string; commands: string[]; hides?: string; noise?: string[]; repeats?: ShellRepeats };

export type ShellOutput = { schema_version?: number; plain_env?: Record<string, string>; wrappers?: string[]; filters?: ShellFilter[] };
