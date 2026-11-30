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

export const PICKS: Pick[] = [
  {
    key: "branch",
    capability: "code",
    icon: "branch",
    label: { en: "Choose branch", es: "Seleccionar rama", pt: "Selecionar branch" },
    placeholder: { en: "Search branch", es: "Buscar rama", pt: "Buscar branch" },
    empty: { en: "No branches found.", es: "No se encontraron ramas.", pt: "Nenhum branch encontrado." },
    action: "code.branches",
    args: { repo: "{bound}" },
    scope: "repository",
    row: { key: "name", title: "name", default: "default" },
    becomes: "base",
  },
];
