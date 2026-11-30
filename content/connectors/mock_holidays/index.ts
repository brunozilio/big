import { type Creds, type Language, connect, fail, optionalField, pick, setting, settingField, unknownAction } from "sdk/connectors/index.ts";
import { type Holiday, type Holidays, calendar } from "sdk/connectors/contracts.ts";

export const KEY = "mock-holidays";
const EXTRA = "extra";
const DAY = /^\d{4}-\d{2}-\d{2}$/;
const MOST_YEARS = 10;

export const config = {
  extra: { description: "More holidays, as date=name separated by commas, such as 2026-12-24=Véspera de Natal" },
  weekend: { default: "6,7", description: "The weekend, as ISO weekdays from 1 (Monday) to 7 (Sunday)" },
};

const FIXED: [string, string][] = [
  ["01-01", "Confraternização Universal"],
  ["04-21", "Tiradentes"],
  ["05-01", "Dia do Trabalho"],
  ["09-07", "Independência do Brasil"],
  ["10-12", "Nossa Senhora Aparecida"],
  ["11-02", "Finados"],
  ["11-15", "Proclamação da República"],
  ["11-20", "Dia Nacional de Zumbi e da Consciência Negra"],
  ["12-25", "Natal"],
];

const pad = (value: number) => String(value).padStart(2, "0");

export function easter(year: number): string {
  const a = year % 19;
  const b = Math.floor(year / 100);
  const c = year % 100;
  const d = Math.floor(b / 4);
  const e = b % 4;
  const f = Math.floor((b + 8) / 25);
  const g = Math.floor((b - f + 1) / 3);
  const h = (19 * a + b - d - g + 15) % 30;
  const i = Math.floor(c / 4);
  const k = c % 4;
  const l = (32 + 2 * e + 2 * i - h - k) % 7;
  const m = Math.floor((a + 11 * h + 22 * l) / 451);
  const month = Math.floor((h + l - 7 * m + 114) / 31);
  const day = ((h + l - 7 * m + 114) % 31) + 1;
  return `${year}-${pad(month)}-${pad(day)}`;
}

function shifted(date: string, days: number): string {
  const moment = new Date(`${date}T00:00:00Z`);
  moment.setUTCDate(moment.getUTCDate() + days);
  return moment.toISOString().slice(0, 10);
}

export function national(year: number): Holiday[] {
  const fixed = FIXED.map(([day, name]) => ({ date: `${year}-${day}`, name }));
  return [...fixed, { date: shifted(easter(year), -2), name: "Paixão de Cristo" }];
}

export function extraOf(text: unknown): Holiday[] {
  const pieces = String(text ?? "").split(",").map((piece) => piece.trim()).filter((piece) => piece !== "");
  return pieces.flatMap((piece) => {
    const [date, ...name] = piece.split("=");
    return DAY.test(date.trim()) ? [{ date: date.trim(), name: name.join("=").trim() }] : [];
  });
}

export function weekendOf(text: unknown): number[] {
  const days = String(text ?? config.weekend.default).split(",").map((day) => Number(day.trim()));
  return days.filter((day) => Number.isInteger(day) && day >= 1 && day <= 7);
}

export function holidays(from: string, to: string, extra: Holiday[], weekend: number[]): Holidays {
  if (!DAY.test(from) || !DAY.test(to) || to < from) fail("permanent", "from and to are dates like 2026-01-01, from first");
  const first = Number(from.slice(0, 4));
  const last = Number(to.slice(0, 4));
  if (last - first >= MOST_YEARS) fail("permanent", `ask for at most ${MOST_YEARS} years at once`);
  const all: Holiday[] = [];
  for (let year = first; year <= last; year += 1) all.push(...national(year));
  const inside = [...all, ...extra].filter((holiday) => holiday.date >= from && holiday.date <= to);
  inside.sort((left, right) => left.date.localeCompare(right.date));
  return { holidays: inside, weekend };
}

function fieldsOf(language: Language) {
  const label = pick(language, "Extra holidays", "Feriados extra", "Feriados extras");
  const help = pick(language, "date=name, separated by commas", "fecha=nombre, separados por comas", "data=nome, separados por vírgula");
  return [optionalField(settingField(EXTRA, label, help))];
}

export function provider() {
  return {
    schema_version: 2,
    key: KEY,
    name: "Holidays (sample)",
    logo: "logo.svg",
    capabilities: ["calendar"],
    auth: { kind: "token", fields: fieldsOf("en"), form: "bearer" },
    actions: calendar(),
  };
}

export function presentation({ language }: { language: Language }) {
  return {
    description: pick(language, "Sample national holidays for business-day calendars", "Feriados nacionales de ejemplo para días hábiles", "Feriados nacionais de exemplo para dias úteis"),
    group: "calendar",
    group_label: pick(language, "Calendars", "Calendarios", "Calendários"),
    button: connect(language),
    site: pick(language, "the sample calendar", "del calendario de ejemplo", "do calendário de exemplo"),
    choose_title: "",
    hidden: false,
  };
}

export function call({ action, args, creds }: { action: string; args: Record<string, unknown>; creds: Creds }, ctx) {
  if (action !== "calendar.holidays") return unknownAction(action);
  const extra = [...extraOf(ctx.config?.extra), ...extraOf(setting(creds, EXTRA))];
  return holidays(String(args?.from ?? ""), String(args?.to ?? ""), extra, weekendOf(ctx.config?.weekend));
}

export function accounts() {
  return [{ id: KEY, label: KEY, settings: {} }];
}
