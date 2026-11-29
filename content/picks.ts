type Text = { en: string; es: string; pt: string };

export type Pick = {
  key: string;
  capability: string;
  label: Text | string;
  placeholder?: Text | string;
  empty?: Text | string;
  start?: Text | string;
  icon?: string;
  action: string;
  args?: Record<string, unknown>;
  scope?: "application" | "repository";
  list?: string;
  row: { key: string; title?: string; detail?: string; default?: string; muted?: string };
  badge?: { field: string; label: Text | string };
  becomes: { source: string; label?: Text | string } | "base";
  typed?: { pattern: string; subject: string }[];
  excludes?: string[];
  hidden?: boolean;
};

export const PICKS: Pick[] = [
  {
    key: "issue",
    capability: "tracker",
    label: { en: "Import {provider} issue", es: "Importar incidencia de {provider}", pt: "Importar issue do {provider}" },
    placeholder: { en: "Search {provider} issues", es: "Buscar incidencias de {provider}", pt: "Buscar issue do {provider}" },
    empty: { en: "No issues found.", es: "No se encontraron incidencias.", pt: "Nenhuma issue encontrada." },
    start: { en: "Plan", es: "Planificar", pt: "Planejar" },
    action: "tracker.search",
    args: { query: "{query}", limit: 20, pick: true, project: "{bound}" },
    scope: "application",
    list: "issues",
    row: { key: "ref", title: "title", detail: "type" },
    badge: { field: "sprint", label: { en: "In sprint", es: "En el sprint", pt: "Na sprint" } },
    becomes: { source: "issue" },
  },
  {
    key: "pull",
    capability: "code",
    icon: "hGitPullRequest",
    label: { en: "Import pull request", es: "Importar pull request", pt: "Importar pull request" },
    placeholder: { en: "Search open pull requests or paste the link", es: "Buscar pull request abierto o pegar el enlace", pt: "Buscar pull request aberto ou colar o link" },
    empty: { en: "No open pull requests.", es: "No hay pull requests abiertos.", pt: "Nenhum pull request aberto." },
    start: { en: "Start", es: "Empezar", pt: "Começar" },
    action: "code.pull_requests",
    args: { repo: "{bound}" },
    scope: "repository",
    row: { key: "ref", title: "title", detail: "head", muted: "draft" },
    becomes: { source: "pull_request" },
    excludes: ["branch"],
    typed: [
      { pattern: "^https?://[^/]+/(.+?)(?:/-)?/(?:pull|pulls|pull-requests|merge_requests)/(\\d+)", subject: "{1}#{2}" },
      { pattern: "^#?(\\d+)$", subject: "{bound}#{1}" },
      { pattern: "^(.+#\\d+)$", subject: "{1}" },
    ],
  },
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
