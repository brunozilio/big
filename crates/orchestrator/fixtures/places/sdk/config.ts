export type ConfigField = { type?: "string" | "integer" | "number" | "boolean" | "list"; required?: boolean; default?: unknown; choices?: string[]; description?: string };

export type ConfigSchema = Record<string, ConfigField>;
