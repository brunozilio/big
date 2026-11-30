import { eventExample, eventMore, fieldExample, GROUP, reconcileExample, stepExample, USE, workflowExample } from "./examples.ts";

export type Value = { value: string; info?: string; example?: string; more?: Hinted };

export type Hinted = { name: string; type?: string; info?: string; example?: string; values?: Value[]; fields?: Hinted[] };

export type Call = Hinted & { from?: string; within?: string };

export type Text = { en: string; es: string; pt: string };

export type Facts = {
  catalog?: { connectors?: { connector?: string; name?: string; events?: Record<string, unknown>[] }[]; platform?: { name: string }[] };
  kinds?: string[];
  agents?: Value[];
  modules?: [string, string][];
  call?: (name: string, value: unknown) => unknown;
};

type Say = (text: Text) => string;

const t = (en: string, es: string, pt: string): Text => ({ en, es, pt });

const say = (language: string): Say => (text) => (language === "en" ? text.en : language === "es" ? text.es : text.pt);

const COMMON: Record<string, { type: string; info: Text }> = {
  id: { type: "string", info: t("Name of the step inside the workflow", "Nombre de la etapa dentro del workflow", "Nome da etapa dentro do workflow") },
  label: { type: "string", info: t("Text shown on the step", "Texto que se muestra en la etapa", "Texto mostrado na etapa") },
  icon: { type: "string", info: t("Icon of the step", "Icono de la etapa", "Ícone da etapa") },
  doing: { type: "string", info: t("Text shown while the step runs", "Texto mientras la etapa se ejecuta", "Texto mostrado enquanto a etapa roda") },
  needs: { type: "string[]", info: t("Steps that must finish first", "Etapas que deben terminar antes", "Etapas que precisam terminar antes") },
  when: { type: "string", info: t("Whether it runs after a failure", "Si se ejecuta después de un fallo", "Se roda depois de uma falha") },
  if: { type: "(ctx) => boolean", info: t("Runs only when it is true", "Se ejecuta solo si es verdadero", "Só roda quando for verdadeiro") },
  forEach: { type: "(ctx) => unknown[]", info: t("Runs once per entry of the list", "Se ejecuta una vez por elemento", "Roda uma vez por item da lista") },
  concurrency: { type: "number", info: t("How many entries run at the same time", "Cuántos elementos corren a la vez", "Quantos itens rodam ao mesmo tempo") },
  failFast: { type: "boolean", info: t("Stops at the first failure", "Se detiene en el primer fallo", "Para na primeira falha") },
  onFail: { type: "string", info: t("What happens, or the step it goes back to, when it fails", "Qué pasa, o a qué etapa vuelve, si falla", "O que acontece, ou para qual etapa volta, quando falha") },
  rerun: { type: "number", info: t("How many times it runs again before failing", "Cuántas veces se repite antes de fallar", "Quantas vezes roda de novo antes de falhar") },
  retries: { type: "number", info: t("How many times it goes back before asking a person", "Cuántas veces vuelve antes de preguntar", "Quantas vezes volta antes de perguntar a uma pessoa") },
  status: { type: "string | { category }", info: t("Status the item takes when the step starts", "Estado del ítem al empezar la etapa", "Status do item quando a etapa começa") },
  doneStatus: { type: "string | { category }", info: t("Status the item takes when the step ends", "Estado del ítem al terminar la etapa", "Status do item quando a etapa termina") },
};

const KNOWN: Record<string, { type: string; info: Text }> = {
  agent: { type: "string", info: t("Agent that does the work", "Agente que hace el trabajo", "Agente que faz o trabalho") },
  prompt: { type: "string | (ctx) => string", info: t("What is asked of the agent", "Lo que se pide al agente", "O que é pedido ao agente") },
  model: { type: "string", info: t("Model the agent runs with", "Modelo del agente", "Modelo com que o agente roda") },
  mode: { type: "string", info: t("What the agent may do on its own", "Lo que el agente puede hacer solo", "O que o agente pode fazer sozinho") },
  timeout: { type: "number", info: t("Time limit, in milliseconds", "Tiempo límite, en milisegundos", "Tempo limite, em milissegundos") },
  askTimeout: { type: "number", info: t("How long a question waits, in milliseconds", "Cuánto espera una pregunta, en milisegundos", "Quanto uma pergunta espera, em milissegundos") },
  waitTimeout: { type: "number", info: t("How long it waits for a person, in milliseconds", "Cuánto espera a una persona, en milisegundos", "Quanto espera por uma pessoa, em milissegundos") },
  retry: { type: "object", info: t("How a temporary failure is tried again", "Cómo se reintenta un fallo temporal", "Como uma falha temporária é tentada de novo") },
  budgetUsd: { type: "number", info: t("Spending limit, in dollars", "Límite de gasto, en dólares", "Limite de gasto, em dólares") },
  onBudget: { type: "string", info: t("What happens at the spending limit", "Qué pasa al llegar al límite de gasto", "O que acontece no limite de gasto") },
  onChanges: { type: "string", info: t("Step it goes back to when changes are requested", "Etapa a la que vuelve si se piden cambios", "Etapa para onde volta quando pedem mudanças") },
  onReject: { type: "string", info: t("Step it goes back to when it is rejected", "Etapa a la que vuelve si se rechaza", "Etapa para onde volta quando é rejeitado") },
  action: { type: "string", info: t("Connector action to call", "Acción del conector", "Ação do conector a chamar") },
  args: { type: "object", info: t("What the action receives", "Lo que recibe la acción", "O que a ação recebe") },
  connection: { type: "string", info: t("Connection used", "Conexión usada", "Conexão usada") },
  capability: { type: "string", info: t("Capability used", "Capacidad usada", "Capacidade usada") },
  run: { type: "string", info: t("What to run", "Qué ejecutar", "O que executar") },
  event: { type: "string", info: t("Event that ends the wait", "Evento que termina la espera", "Evento que encerra a espera") },
  fields: { type: "object", info: t("Fields used or asked for", "Campos usados o pedidos", "Campos usados ou pedidos") },
  text: { type: "string", info: t("Text shown", "Texto que se muestra", "Texto mostrado") },
  question: { type: "string", info: t("Question asked", "Pregunta", "Pergunta feita") },
  assignTo: { type: "role() | person() | inGroup()", info: t("Who answers", "Quién responde", "Quem responde") },
  worktree: { type: "string", info: t("Folder copy the agent works in", "Copia de la carpeta donde trabaja el agente", "Cópia da pasta onde o agente trabalha") },
};

const MODES: [string, Text][] = [
  ["auto", t("Acts on its own", "Actúa solo", "Age sozinho")],
  ["ask", t("Asks before each action", "Pregunta antes de cada acción", "Pergunta antes de cada ação")],
  ["read", t("Only reads", "Solo lee", "Só lê")],
];

const WHENS: [string, Text][] = [
  ["success", t("Only if all went well so far", "Solo si todo fue bien hasta aquí", "Só se tudo deu certo até aqui")],
  ["failure", t("Only after a failure", "Solo después de un fallo", "Só depois de uma falha")],
  ["always", t("In any case", "En cualquier caso", "Em qualquer caso")],
];

const FAILURES: [string, Text][] = [
  ["ask", t("Asks a person", "Pregunta a una persona", "Pergunta a uma pessoa")],
  ["fail", t("Ends the item with a failure", "Termina el ítem con fallo", "Encerra o item com falha")],
  ["continue", t("Goes on", "Sigue adelante", "Segue adiante")],
  ["skip", t("Skips the step", "Omite la etapa", "Pula a etapa")],
];

const BUDGETS: [string, Text][] = [
  ["ask", t("Asks a person", "Pregunta a una persona", "Pergunta a uma pessoa")],
  ["stop", t("Stops", "Se detiene", "Para")],
];

const CATEGORIES: [string, Text][] = [
  ["todo", t("To do", "Por hacer", "A fazer")],
  ["doing", t("In progress", "En curso", "Em andamento")],
  ["done", t("Done", "Hecho", "Feito")],
];

const DEFAULTED = new Set(["step", "const", "default"]);

const unique = (names: string[]): string[] => [...new Set(names)];

const found = (source: string, pattern: RegExp): string[] => [...source.matchAll(pattern)].map((match) => match[1]);

const optionsIn = (source: string): string[] => unique(found(source, /\bopts\.([A-Za-z_]\w*)/g));

function functionBody(source: string, name: string): string {
  const from = source.search(new RegExp(`function ${name}\\(`));
  if (from < 0) return "";
  const end = source.indexOf("\n}", from);
  return source.slice(from, end < 0 ? undefined : end);
}

function beside(path: string, relative: string): string {
  const parts = path.split("/").slice(0, -1);
  for (const piece of relative.split("/")) {
    if (piece === "..") parts.pop();
    else if (piece !== ".") parts.push(piece);
  }
  return parts.join("/");
}

function borrowed(path: string, source: string, modules: Map<string, string>): string[] {
  return [...source.matchAll(/import \{([^}]*)\} from "(\.[^"]+)"/g)].flatMap((match) => {
    const from = modules.get(beside(path, match[2])) ?? "";
    const names = match[1].split(",").map((name) => name.trim().split(/\s+as\s+/)[0]).filter((name) => name !== "");
    return names.flatMap((name) => (new RegExp(`\\b${name}\\([^)]*\\bopts\\b`).test(source) ? optionsIn(functionBody(from, name)) : []));
  });
}

function values(name: string, facts: Facts, steps: Value[], speak: Say): Pick<Hinted, "values" | "fields"> {
  if (name === "agent") return { values: facts.agents ?? [] };
  const told = (listed: [string, Text][]): Value[] => listed.map(([value, info]) => ({ value, info: speak(info) }));
  if (name === "onFail") return { values: [...steps, ...told(FAILURES)] };
  if (["onChanges", "onReject", "needs"].includes(name)) return { values: steps };
  if (name === "mode") return { values: told(MODES) };
  if (name === "when") return { values: told(WHENS) };
  if (name === "onBudget") return { values: told(BUDGETS) };
  if (name === "event") return { values: events(facts, speak) };
  if (name === "status" || name === "doneStatus") {
    return { fields: [{ name: "category", type: "string", values: told(CATEGORIES) }] };
  }
  return {};
}

const PLATFORM: Record<string, Text> = {
  "item.step.finished": t("A step of another item ended", "Terminó una etapa de otro ítem", "Uma etapa de outro item terminou"),
  "factory.gate.escaped": t("A defect got past a check", "Un defecto pasó una verificación", "Um defeito passou por uma verificação"),
  "factory.step.recurring": t("The same step keeps failing", "La misma etapa falla repetidamente", "A mesma etapa falha repetidamente"),
  schedule: t("At a set time", "En un horario definido", "Em um horário definido"),
};

const SCHEDULE_FIELDS: Record<string, Text> = {
  cron: t("When it fires: minute hour day month weekday", "Cuándo se dispara: minuto hora día mes día de la semana", "Quando dispara: minuto hora dia mês dia da semana"),
  zone: t("Time zone of the cron and of the dates", "Zona horaria del cron y de las fechas", "Fuso do cron e das datas"),
  title: t("Title of the items it opens", "Título de los ítems que abre", "Título dos itens que abre"),
  applications: t("One item per application or repository with this link", "Un ítem por aplicación o repositorio con este vínculo", "Um item por aplicação ou repositório com este vínculo"),
  label: t("Link that names the repository in the title", "Vínculo que nombra el repositorio en el título", "Vínculo que dá nome ao repositório no título"),
  from: t("First day it fires, included", "Primer día en que se dispara, incluido", "Primeiro dia em que dispara, incluído"),
  until: t("Last day it fires, included", "Último día en que se dispara, incluido", "Último dia em que dispara, incluído"),
  businessDays: t("Only on business days of the connected calendars", "Solo en días hábiles de los calendarios conectados", "Só nos dias úteis dos calendários conectados"),
  input: t("What the item starts with", "Con qué empieza el ítem", "Com o que o item começa"),
};

function explained(name: string, more: Hinted | undefined, speak: Say): Hinted | undefined {
  if (name !== "schedule" || !more?.fields) return more;
  return { ...more, fields: more.fields.map((field) => (SCHEDULE_FIELDS[field.name] ? { ...field, info: speak(SCHEDULE_FIELDS[field.name]) } : field)) };
}

function typesOf(schema: unknown): Record<string, unknown> {
  const properties = schema !== null && typeof schema === "object" ? (schema as { properties?: unknown }).properties : undefined;
  return properties !== null && typeof properties === "object" ? (properties as Record<string, unknown>) : {};
}

function events(facts: Facts, speak: Say): Value[] {
  const listed: Value[] = [];
  for (const connector of facts.catalog?.connectors ?? []) {
    for (const event of connector.events ?? []) {
      const name = typeof event.name === "string" ? event.name : "";
      const label = typeof event.label === "string" ? event.label : "";
      const filters = Array.isArray(event.filters) ? event.filters.filter((filter) => typeof filter === "string") : [];
      const info = [connector.name ?? connector.connector ?? "", label, filters.length > 0 ? `{ ${filters.join(", ")} }` : ""].filter((text) => text !== "").join(" · ");
      for (const value of [name, ...(Array.isArray(event.aliases) ? event.aliases : [])]) {
        if (typeof value === "string" && value !== "" && !listed.some((had) => had.value === value)) listed.push({ value, info, example: eventExample(value, filters), more: eventMore(value, filters, typesOf(event.schema)) });
      }
    }
  }
  for (const event of facts.catalog?.platform ?? []) {
    const told = PLATFORM[event.name];
    listed.push({ value: event.name, info: told ? speak(told) : undefined, example: eventExample(event.name, []), more: explained(event.name, eventMore(event.name, [], {}), speak) });
  }
  return listed;
}

type Declared = { type?: string; info?: Text | string; example?: string; values?: string[]; from?: "agents" | "steps" | "events" };

function optionsOf(declared: unknown): Record<string, Declared> {
  return declared !== null && typeof declared === "object" ? (declared as Record<string, Declared>) : {};
}

function field(name: string, facts: Facts, steps: Value[], speak: Say, own: Record<string, Declared>): Hinted {
  const known = COMMON[name] ?? KNOWN[name];
  const declared = own[name];
  const info = declared?.info ?? known?.info;
  const made: Hinted = {
    name,
    type: declared?.type ?? known?.type,
    info: typeof info === "string" ? info : info ? speak(info) : undefined,
    ...values(name, facts, steps, speak),
    ...(declared?.from ? { values: declared.from === "agents" ? (facts.agents ?? []) : declared.from === "steps" ? steps : events(facts, speak) } : {}),
    ...(declared?.values ? { values: declared.values.map((value) => ({ value })) } : {}),
  };
  const shown = ["onFail", "retries"].includes(name) ? steps : made.values;
  return { ...made, example: name === "run" || name === "event" ? eventOrRun(name, made, declared) : fieldExample(name, made.type, shown, declared?.example) };
}

function eventOrRun(name: string, made: Hinted, declared: Declared | undefined): string | undefined {
  const first = made.values?.[0]?.value;
  return declared?.example ?? (name === "event" && first ? `event: ${JSON.stringify(first)}` : undefined);
}

export type Root = { entry: string; from: string };

function stepCalls(roots: Root[], facts: Facts, steps: Value[], speak: Say): Call[] {
  const modules = new Map(facts.modules ?? []);
  const calls: Call[] = [];
  for (const root of roots) {
    const index = modules.get(root.entry) ?? "";
    for (const match of index.matchAll(/export \{([^}]*)\} from "(\.[^"]+)"/g)) {
      const path = beside(root.entry, match[2]);
      const source = modules.get(path) ?? "";
      for (const piece of match[1].split(",")) {
        const [imported, shown] = piece.trim().split(/\s+as\s+/);
        if (imported !== "default" || !shown || DEFAULTED.has(shown) || !/\bstep\(\{/.test(source) || calls.some((had) => had.name === shown)) continue;
        const own = /export const options\b/.test(source) ? optionsOf(facts.call?.("value", { path, name: "options" })) : {};
        const names = unique([...Object.keys(own), ...optionsIn(source), ...borrowed(path, source, modules), ...Object.keys(COMMON)]);
        const fields = names.map((name) => field(name, facts, steps, speak, own));
        calls.push({
          name: shown,
          from: root.from,
          within: "steps",
          info: /\blabel: "([^"]*)"/.exec(source)?.[1],
          example: stepExample(shown, source, fields, names.filter((name) => !(name in COMMON) || name in own || optionsIn(source).includes(name))),
          fields,
        });
      }
    }
  }
  return calls;
}

function workflowCall(facts: Facts, speak: Say): Call {
  const kinds = (facts.kinds ?? []).map((value) => ({ value }));
  const event = events(facts, speak)[0]?.value;
  const text = (name: string, type: string, info: Text, more: Partial<Hinted> = {}): Hinted => ({ name, type, info: speak(info), example: fieldExample(name, type, more.values), ...more });
  return {
    name: "workflow",
    from: "sdk",
    info: speak(t("Declares the workflow", "Declara el workflow", "Declara o workflow")),
    example: workflowExample(facts, event),
    fields: [
      text("schema_version", "number", t("Version of the workflow format", "Versión del formato del workflow", "Versão do formato do workflow")),
      text("name", "string", t("Name of the workflow, unique", "Nombre del workflow, único", "Nome do workflow, único")),
      text("default", "boolean", t("Used when the item does not choose another", "Se usa cuando el ítem no elige otro", "Usado quando o item não escolhe outro")),
      text("accepts", "string[]", t("Where an item may start from", "De dónde puede empezar un ítem", "De onde um item pode começar"), { values: kinds }),
      text("triggers", "on(...)[]", t("Events that start an item by themselves", "Eventos que inician un ítem solos", "Eventos que iniciam um item sozinhos"), { example: `triggers: [${event ? eventExample(event, []) : ""}]` }),
      text("steps", "step()[]", t("Steps the item goes through, in order", "Etapas que recorre el ítem, en orden", "Etapas que o item percorre, em ordem"), { example: `steps: [\n  draft({ agent: ${JSON.stringify(facts.agents?.[0]?.value ?? "drafter")} }),\n  review({ onChanges: "draft" }),\n  deliver(),\n]` }),
      text("run", "(ctx) => Promise", t("Code that runs the item, instead of steps", "Código que ejecuta el ítem, en vez de etapas", "Código que roda o item, no lugar das etapas")),
      text("branches", "(asked) => object", t("Branch of each item and where it starts", "Branch de cada ítem y de dónde parte", "Branch de cada item e de onde ele parte")),
      text("statuses", "string[]", t("Statuses the workflow uses", "Estados que usa el workflow", "Status que o workflow usa")),
      text("reconcile", "object", t("How the outside state is followed", "Cómo se sigue el estado externo", "Como o estado de fora é acompanhado"), { example: reconcileExample(event) }),
      text("groups", "boolean | object", t("Gathers items in one", "Reúne ítems en uno", "Reúne itens em um só")),
      text("aside", "boolean", t("A side conversation, outside the board", "Conversación aparte, fuera del tablero", "Conversa à parte, fora do quadro")),
      text("output", "object", t("What the workflow delivers", "Lo que entrega el workflow", "O que o workflow entrega")),
    ],
  };
}

export function workflowHints(roots: Root[], facts: Facts & { source: string; language: string }, steps: string[]): Call[] {
  const speak = say(facts.language);
  const here = steps.map((value) => ({ value }));
  const listened = events(facts, speak);
  const call = (name: string, info: Text, more: Partial<Call> = {}): Call => ({ name, from: "sdk", info: speak(info), ...more });
  const common = Object.keys(COMMON).map((name) => field(name, facts, here, speak, {}));
  return [
    workflowCall(facts, speak),
    call("on", t("An event that starts an item: on(event, filter)", "Un evento que inicia un ítem: on(evento, filtro)", "Um evento que inicia um item: on(evento, filtro)"), { within: "triggers", values: listened, example: listened[0]?.example }),
    call("group", t("Steps gathered under one name", "Etapas reunidas bajo un nombre", "Etapas reunidas sob um nome"), { within: "steps", example: GROUP, fields: [{ name: "steps", type: "step()[]" }, ...common] }),
    call("use", t("Runs another workflow as a step", "Ejecuta otro workflow como etapa", "Roda outro workflow como etapa"), { within: "steps", example: USE }),
    ...stepCalls(roots, facts, here, speak),
  ];
}
