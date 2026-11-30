export const schema_version = 1;

type Interpreted = { cron: string; zone: string | null; businessDays: boolean; summary: string };

type Days = { weekdays: number[]; monthDay: number | null; daily: boolean; business: boolean };

const WEEKDAYS = ["domingo", "segunda", "terca", "quarta", "quinta", "sexta", "sabado"];

const NAMES: Record<string, string[]> = {
  pt: ["domingo", "segunda", "terça", "quarta", "quinta", "sexta", "sábado"],
  en: ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"],
  es: ["domingo", "lunes", "martes", "miércoles", "jueves", "viernes", "sábado"],
};

const WORDS: Record<string, Record<string, string>> = {
  pt: { business: "Todo dia útil", daily: "Todo dia", month: "Todo dia {day} do mês", span: "De {first} a {last}", one: "Toda {day}", and: "e", at: "às {time}", minutes: "a cada {n} min", hours: "a cada {n} h" },
  en: { business: "Every business day", daily: "Every day", month: "Every month on day {day}", span: "From {first} to {last}", one: "Every {day}", and: "and", at: "at {time}", minutes: "every {n} min", hours: "every {n} h" },
  es: { business: "Cada día hábil", daily: "Cada día", month: "Cada mes el día {day}", span: "De {first} a {last}", one: "Cada {day}", and: "y", at: "a las {time}", minutes: "cada {n} min", hours: "cada {n} h" },
};

const JOINED: [string, string][] = [
  ["-feira", ""],
  ["meio-dia", "meiodia"],
  ["meio dia", "meiodia"],
  ["meia-noite", "meianoite"],
  ["meia noite", "meianoite"],
  ["fim de semana", "fimdesemana"],
  ["dias uteis", "diasuteis"],
  ["dia util", "diasuteis"],
];

const PLAIN: Record<string, string> = { á: "a", à: "a", â: "a", ã: "a", é: "e", ê: "e", í: "i", ó: "o", ô: "o", õ: "o", ú: "u", ü: "u", ç: "c" };

const ZONE =/^(UTC|[A-Za-z_]+(\/[A-Za-z0-9_+\-]+)+)$/;
const TIME = /^(\d{1,2})(?:h(\d{2})?|:(\d{2}))$/;

const fill = (template: string, values: Record<string, string | number>) =>
  template.replace(/\{(\w+)\}/g, (_, name) => String(values[name] ?? ""));

function plain(text: string): string {
  const lowered = [...text.toLowerCase()].map((letter) => PLAIN[letter] ?? letter).join("");
  return JOINED.reduce((done, [from, to]) => done.split(from).join(to), lowered);
}

function split(text: string): { zone: string | null; words: string[] } {
  let zone: string | null = null;
  const rest: string[] = [];
  for (const raw of text.split(/\s+/).filter(Boolean)) {
    const token = raw.replace(/^[,.;()]+|[,.;()]+$/g, "");
    if (zone === null && ZONE.test(token)) zone = token;
    else rest.push(token);
  }
  return { zone, words: plain(rest.join(" ")).split(/[\s,;.]+/).filter(Boolean) };
}

const weekday = (word: string | undefined) => (word === undefined ? -1 : WEEKDAYS.indexOf(word.replace(/s$/, "")));

const number = (word: string | undefined) => (word !== undefined && /^\d+$/.test(word) ? Number(word) : null);

function daysOf(words: string[]): Days {
  const days: Days = { weekdays: [], monthDay: null, daily: false, business: false };
  for (let at = 0; at < words.length; at += 1) {
    const word = words[at];
    const from = weekday(word);
    const day = number(words[at + 1]);
    if (from >= 0) {
      const to = words[at + 1] === "a" ? weekday(words[at + 2]) : -1;
      if (to >= from) {
        for (let each = from; each <= to; each += 1) days.weekdays.push(each);
        at += 2;
      } else days.weekdays.push(from);
    } else if (word === "diasuteis") {
      days.weekdays.push(1, 2, 3, 4, 5);
      days.business = true;
    } else if (word === "fimdesemana") days.weekdays.push(0, 6);
    else if (word === "dia" && day !== null && day >= 1 && day <= 31) {
      days.monthDay = day;
      at += 1;
    } else if (word === "diariamente" || word === "dias" || (word === "dia" && words[at - 1] === "todo")) days.daily = true;
  }
  days.weekdays = [...new Set(days.weekdays)].sort((left, right) => left - right);
  return days;
}

function everyOf(words: string[]): { minutes: number } | { hours: number } | null {
  const at = words.indexOf("cada");
  if (at < 0) return null;
  const count = number(words[at + 1]);
  const unit = (count === null ? words[at + 1] : words[at + 2])?.replace(/s$/, "");
  const n = count ?? 1;
  if (unit === "minuto" && n >= 1 && n <= 59) return { minutes: n };
  if (unit === "hora" && n >= 1 && n <= 23) return { hours: n };
  return null;
}

function timeOf(words: string[]): [number, number] | null {
  for (const [at, word] of words.entries()) {
    let found: [number, number] | null = null;
    if (word === "meiodia") found = [12, 0];
    else if (word === "meianoite") found = [0, 0];
    else {
      const caught = TIME.exec(word);
      if (caught) found = [Number(caught[1]), Number(caught[2] ?? caught[3] ?? 0)];
      else if (at > 0 && (words[at - 1] === "as" || words[at - 1] === "a") && number(word) !== null) found = [Number(word), 0];
    }
    if (found === null) continue;
    const late = words[at + 1] === "da" && (words[at + 2] === "tarde" || words[at + 2] === "noite");
    const hour = late && found[0] < 12 ? found[0] + 12 : found[0];
    return hour <= 23 && found[1] <= 59 ? [hour, found[1]] : null;
  }
  return null;
}

function span(days: Days): [number, number] | null {
  const all = days.weekdays;
  const contiguous = all.length > 2 && all.every((day, at) => at === 0 || day === all[at - 1] + 1);
  return contiguous ? [all[0], all[all.length - 1]] : null;
}

function daysSaid(days: Days, language: string): string {
  const words = WORDS[language] ?? WORDS.pt;
  const names = (NAMES[language] ?? NAMES.pt);
  const named = days.weekdays.map((day) => names[day]);
  const both = span(days);
  if (days.business) return words.business;
  if (named.length === 0) return days.monthDay === null ? words.daily : fill(words.month, { day: days.monthDay });
  if (both) return fill(words.span, { first: names[both[0]], last: names[both[1]] });
  if (named.length === 1) return fill(words.one, { day: named[0] });
  return fill(words.one, { day: `${named.slice(0, -1).join(", ")} ${words.and} ${named[named.length - 1]}` });
}

export function interpret({ phrase, language }: { phrase?: string; language?: string } = {}): Interpreted | null {
  const code = String(language ?? "pt").slice(0, 2);
  const words = WORDS[code] ?? WORDS.pt;
  const { zone, words: tokens } = split(String(phrase ?? ""));
  const days = daysOf(tokens);
  const every = everyOf(tokens);
  let minute: string;
  let hour: string;
  let when: string;
  if (every && "minutes" in every) [minute, hour, when] = [`*/${every.minutes}`, "*", fill(words.minutes, { n: every.minutes })];
  else if (every) [minute, hour, when] = ["0", `*/${every.hours}`, fill(words.hours, { n: every.hours })];
  else {
    const time = timeOf(tokens);
    if (time === null || (!days.daily && days.weekdays.length === 0 && days.monthDay === null)) return null;
    const clock = `${String(time[0]).padStart(2, "0")}:${String(time[1]).padStart(2, "0")}`;
    [minute, hour, when] = [String(time[1]), String(time[0]), fill(words.at, { time: clock })];
  }
  const both = span(days);
  const weekdays = days.weekdays.length === 0 ? "*" : both ? `${both[0]}-${both[1]}` : days.weekdays.join(",");
  const cron = `${minute} ${hour} ${days.monthDay ?? "*"} * ${weekdays}`;
  const summary = `${daysSaid(days, code)} ${when}${zone ? ` (${zone})` : ""}`;
  return { cron, zone, businessDays: days.business, summary };
}
