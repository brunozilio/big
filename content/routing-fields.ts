export const fields = [
  {
    key: "person",
    fact: "person.id",
    values: "people",
    label: { en: "Person", es: "Persona", pt: "Pessoa" },
  },
  {
    key: "group",
    fact: ["person.groups", "group", "application.group"],
    values: "groups",
    label: { en: "Group", es: "Grupo", pt: "Grupo" },
  },
  {
    key: "role",
    fact: "role",
    values: "tiers",
    label: { en: "Role", es: "Rol", pt: "Papel" },
  },
  {
    key: "purpose",
    fact: "purpose",
    values: "purposes",
    label: { en: "Purpose", es: "Finalidad", pt: "Finalidade" },
  },
  {
    key: "application",
    fact: "application.id",
    values: "applications",
    label: { en: "Application", es: "Aplicación", pt: "Aplicação" },
  },
  {
    key: "workflow",
    fact: "workflow",
    values: "workflows",
    label: { en: "Workflow", es: "Flujo de trabajo", pt: "Fluxo" },
  },
  {
    key: "provider",
    fact: "provider",
    values: "providers",
    label: { en: "Provider", es: "Proveedor", pt: "Provedor" },
  },
  {
    key: "agent",
    fact: "agent",
    values: "agents",
    label: { en: "Agent", es: "Agente", pt: "Agente" },
  },
];
