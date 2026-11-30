function pick(language: string | undefined, english: string, spanish: string, portuguese: string): string {
  if (language === "en") return english;
  if (language === "es") return spanish;
  return portuguese;
}

export type FieldType = "lines" | "text" | "subfolder" | "remote";

export type Field = {
  key: string;
  type: FieldType;
  label: string;
  placeholder?: string;
  icon?: string;
  brief?: string;
  describe?: string;
  within?: string;
  suggests?: string;
  action?: string;
  row?: { value: string; name?: string; url: string };
};

export function kinds({ language }: { language?: string } = {}) {
  return [
    { key: "application", label: pick(language, "Application", "Aplicación", "Aplicação"), describe: "the code of the product" },
    { key: "library", label: pick(language, "Library", "Biblioteca", "Biblioteca"), describe: "code other repositories depend on" },
    { key: "configuration", label: pick(language, "Configuration", "Configuración", "Configuração"), describe: "settings and deploy configuration" },
    { key: "infrastructure", label: pick(language, "Infrastructure", "Infraestructura", "Infraestrutura"), describe: "infrastructure as code: Terraform, CloudFormation, Helm..." },
    { key: "tests", label: pick(language, "Tests", "Pruebas", "Testes"), describe: "an end-to-end or test suite kept apart" },
  ];
}

export function fields({ language }: { language?: string } = {}): Field[] {
  return [
    {
      key: "remote",
      type: "remote",
      label: pick(language, "Repository", "Repositorio", "Repositório"),
      placeholder: pick(language, "Choose a repository", "Elegir repositorio", "Escolher repositório"),
      suggests: "code",
      action: "code.repos",
      row: { value: "ref", name: "name", url: "url" },
    },
    {
      key: "run",
      type: "lines",
      label: pick(language, "Run", "Ejecutar", "Rodar"),
      icon: "play",
      brief: "To run",
      describe: "The commands that run the application in this repository, one per process.",
    },
    {
      key: "verify",
      type: "lines",
      label: pick(language, "Verification", "Verificación", "Verificação"),
      icon: "check",
      brief: "To verify",
      describe: "The commands that check a change in this repository (tests, lint).",
    },
    {
      key: "suite",
      type: "lines",
      label: pick(language, "Suite tests", "Suite", "Suíte"),
      icon: "sTest",
      brief: "Full suite",
      within: "suiteFolder",
      describe: "The commands that run the full suite that lives in this repository.",
    },
    {
      key: "suiteFolder",
      type: "subfolder",
      label: pick(language, "Suite folder", "Carpeta de la suite", "Pasta da suíte"),
      describe: "The folder of the full suite, relative to the repository root. Empty when it is the root.",
    },
  ];
}

export const closing =
  "When a repository has no command listed, discover from its files how it runs, is verified and runs its end-to-end suite. If you create a repository or service that is not in this list, or find out how one of them runs or is verified, record it with `AddRepository` before you finish.";

export const named = "code";
