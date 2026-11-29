export const fields = [
  {
    key: "person",
    fact: "person.id",
    values: "people",
    label: { en: "Person", es: "Persona", pt: "Pessoa" },
  },
  {
    key: "team",
    fact: ["person.teams", "team", "application.team"],
    values: "teams",
    label: { en: "Team", es: "Equipo", pt: "Time" },
  },
  {
    key: "role",
    fact: "role",
    values: "tiers",
    label: { en: "Role", es: "Rol", pt: "Papel" },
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
