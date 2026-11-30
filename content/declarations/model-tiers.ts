import type { ModelTier } from "../sdk/tiers.ts";

export const tiers: ModelTier[] = [
  {
    name: "main",
    about: "the session's own model",
    session: true,
    label: { en: "Main", es: "Principal", pt: "Principal" },
  },
  {
    name: "plan",
    about: "plan mode and the Plan agent",
    modes: ["plan"],
    agents: ["Plan"],
    label: { en: "Planning", es: "Planificación", pt: "Planejamento" },
  },
  {
    name: "explore",
    about: "the Explore agent that searches the code",
    agents: ["Explore"],
    fallback: "small",
    label: { en: "Code search", es: "Búsqueda en el código", pt: "Busca no código" },
  },
  {
    name: "small",
    about: "background chores and mechanical agents: titles, effort picks, web reading, summaries",
    purposes: ["background"],
    weight: "light",
    label: { en: "Small tasks", es: "Tareas pequeñas", pt: "Tarefas pequenas" },
  },
];
