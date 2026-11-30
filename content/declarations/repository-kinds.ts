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

export type Kind = {
  key: string;
  label: string;
  describe?: string;
  workspace?: "folder";
};

export function kinds({ language }: { language?: string } = {}): Kind[] {
  return [
    {
      key: "folder",
      label: pick(language, "Folder", "Carpeta", "Pasta"),
      describe: "a folder the agent works in directly",
      workspace: "folder",
    },
  ];
}

export function fields(_: { language?: string } = {}): Field[] {
  return [];
}

export const closing = "";
