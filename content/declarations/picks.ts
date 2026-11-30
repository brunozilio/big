type Text = { en: string; es: string; pt: string };

export type Pick = {
  key: string;
  capability: string;
  label: Text | string;
  placeholder?: Text | string;
  empty?: Text | string;
  icon?: string;
  action: string;
  args?: Record<string, unknown>;
  scope?: "application" | "repository";
  list?: string;
  row: { key: string; title?: string; detail?: string; default?: string; muted?: string };
  badge?: { field: string; label: Text | string };
  becomes: { source: string; label?: Text | string; resolve?: Resolve } | "base";
  typed?: { pattern: string; subject: string }[];
  excludes?: string[];
  hidden?: boolean;
};

export type Resolve = {
  action: string;
  args: Record<string, unknown>;
  fields: { subject?: string; title?: string; type?: string; repo?: string; head?: string; base?: string };
  optional?: boolean;
};

export const PICKS: Pick[] = [];
