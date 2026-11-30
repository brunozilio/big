export const schema_version = 1;

type Interpreted = { cron: string; zone: string | null; businessDays: boolean; summary: string };

type Part = "morning" | "afternoon" | "night" | "dawn" | "am" | "pm";

type Mark =
  | { kind: "skip" }
  | { kind: "and" }
  | { kind: "to" }
  | { kind: "day" }
  | { kind: "every" }
  | { kind: "daily"; numbered: boolean }
  | { kind: "monthly" }
  | { kind: "business" }
  | { kind: "minutes" }
  | { kind: "hours" }
  | { kind: "hourly" }
  | { kind: "weekday"; day: number }
  | { kind: "weekdays"; days: number[] }
  | { kind: "ordinal"; n: number }
  | { kind: "number"; n: number }
  | { kind: "part"; part: Part }
  | { kind: "at" }
  | { kind: "clock"; hour: number; minute: number };

type Vocabulary = { weekdays: string[][]; phrases: Record<string, Mark>; bareHours: boolean };

type When = { weekdays: number[]; monthDays: number[]; daily: boolean; business: boolean; time: [number, number] | null; minutes: number; hours: number };

const skip = (): Mark => ({ kind: "skip" });
const all = (words: string[], mark: Mark) => Object.fromEntries(words.map((word) => [word, mark]));
const part = (of: Part): Mark => ({ kind: "part", part: of });
const clock = (hour: number): Mark => ({ kind: "clock", hour, minute: 0 });

const WORKING: Mark = { kind: "weekdays", days: [1, 2, 3, 4, 5] };
const WEEKEND: Mark = { kind: "weekdays", days: [0, 6] };

const VOCABULARIES: Record<string, Vocabulary> = {
  pt: {
    bareHours: true,
    weekdays: [["domingo", "domingos", "dom"], ["segunda", "segundas", "seg"], ["terca", "tercas", "ter"], ["quarta", "quartas", "qua"], ["quinta", "quintas", "qui"], ["sexta", "sextas", "sex"], ["sabado", "sabados", "sab"]],
    phrases: {
      ...all(["toda", "todo", "todas", "todos", "o", "os", "aos", "ao", "na", "nas", "no", "nos", "em", "de", "das", "do", "feira", "feiras", "fuso"], skip()),
      ...all(["e"], { kind: "and" }),
      ...all(["a", "ate"], { kind: "to" }),
      ...all(["as"], { kind: "at" }),
      ...all(["dia", "dias"], { kind: "day" }),
      ...all(["a cada", "cada"], { kind: "every" }),
      ...all(["todo dia", "cada dia", "a cada dia"], { kind: "daily", numbered: true }),
      ...all(["todos os dias", "diariamente"], { kind: "daily", numbered: false }),
      ...all(["do mes", "de cada mes", "de todo mes", "por mes", "todo mes", "mensalmente"], { kind: "monthly" }),
      ...all(["dias uteis", "dia util", "todo dia util", "todos os dias uteis"], { kind: "business" }),
      ...all(["dias de semana", "dia de semana"], WORKING),
      ...all(["fim de semana", "fins de semana"], WEEKEND),
      ...all(["minuto", "minutos", "min"], { kind: "minutes" }),
      ...all(["hora", "horas", "h"], { kind: "hours" }),
      ...all(["de hora em hora"], { kind: "hourly" }),
      ...all(["da manha"], part("morning")),
      ...all(["da tarde"], part("afternoon")),
      ...all(["da noite"], part("night")),
      ...all(["da madrugada"], part("dawn")),
      ...all(["am"], part("am")),
      ...all(["pm"], part("pm")),
      ...all(["meio dia", "ao meio dia"], clock(12)),
      ...all(["meia noite", "a meia noite", "as meia noite"], clock(0)),
    },
  },
  en: {
    bareHours: false,
    weekdays: [["sunday", "sundays", "sun"], ["monday", "mondays", "mon"], ["tuesday", "tuesdays", "tue", "tues"], ["wednesday", "wednesdays", "wed"], ["thursday", "thursdays", "thu", "thurs"], ["friday", "fridays", "fri"], ["saturday", "saturdays", "sat"]],
    phrases: {
      ...all(["on", "the", "each", "from", "in", "of"], skip()),
      ...all(["and"], { kind: "and" }),
      ...all(["to", "through", "thru", "until"], { kind: "to" }),
      ...all(["at"], { kind: "at" }),
      ...all(["day", "days"], { kind: "day" }),
      ...all(["every"], { kind: "every" }),
      ...all(["every day", "each day", "everyday", "daily"], { kind: "daily", numbered: false }),
      ...all(["of the month", "of every month", "of each month", "every month", "each month", "monthly"], { kind: "monthly" }),
      ...all(["business day", "business days", "working day", "working days", "workday", "workdays"], { kind: "business" }),
      ...all(["weekday", "weekdays"], WORKING),
      ...all(["weekend", "weekends"], WEEKEND),
      ...all(["minute", "minutes", "min"], { kind: "minutes" }),
      ...all(["hour", "hours", "h"], { kind: "hours" }),
      ...all(["hourly"], { kind: "hourly" }),
      ...all(["in the morning"], part("morning")),
      ...all(["in the afternoon"], part("afternoon")),
      ...all(["in the evening", "at night"], part("night")),
      ...all(["am"], part("am")),
      ...all(["pm"], part("pm")),
      ...all(["noon", "at noon"], clock(12)),
      ...all(["midnight", "at midnight"], clock(0)),
    },
  },
  es: {
    bareHours: true,
    weekdays: [["domingo", "domingos", "dom"], ["lunes", "lun"], ["martes", "mar"], ["miercoles", "mie"], ["jueves", "jue"], ["viernes", "vie"], ["sabado", "sabados", "sab"]],
    phrases: {
      ...all(["todo", "todos", "el", "los", "en", "de", "del"], skip()),
      ...all(["y"], { kind: "and" }),
      ...all(["a", "al", "hasta"], { kind: "to" }),
      ...all(["a las", "a la"], { kind: "at" }),
      ...all(["dia", "dias"], { kind: "day" }),
      ...all(["cada"], { kind: "every" }),
      ...all(["cada dia"], { kind: "daily", numbered: true }),
      ...all(["todos los dias", "diariamente", "a diario"], { kind: "daily", numbered: false }),
      ...all(["del mes", "de cada mes", "cada mes", "todos los meses", "mensualmente"], { kind: "monthly" }),
      ...all(["dias habiles", "dia habil", "dias laborables", "dia laborable"], { kind: "business" }),
      ...all(["entre semana"], WORKING),
      ...all(["fin de semana", "fines de semana"], WEEKEND),
      ...all(["minuto", "minutos", "min"], { kind: "minutes" }),
      ...all(["hora", "horas", "h"], { kind: "hours" }),
      ...all(["de la manana"], part("morning")),
      ...all(["de la tarde"], part("afternoon")),
      ...all(["de la noche"], part("night")),
      ...all(["de la madrugada"], part("dawn")),
      ...all(["am"], part("am")),
      ...all(["pm"], part("pm")),
      ...all(["mediodia", "al mediodia"], clock(12)),
      ...all(["medianoche", "a medianoche", "a la medianoche"], clock(0)),
    },
  },
};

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

const PLAIN: Record<string, string> = { á: "a", à: "a", â: "a", ã: "a", é: "e", ê: "e", í: "i", ó: "o", ô: "o", õ: "o", ú: "u", ü: "u", ç: "c", ñ: "n" };

const ZONE = /^(?:utc|gmt|[a-z_]+(?:\/[a-z0-9_+\-]+)+)$/i;
const TIME = /^(\d{1,2})(?:h(\d{2})?|:(\d{2})h?)?(am|pm)?$/;
const ORDINAL = /^(\d{1,2})(?:st|nd|rd|th|o|º|ª)$/;
const LONGEST = 4;

const fill = (template: string, values: Record<string, string | number>) =>
  template.replace(/\{(\w+)\}/g, (_, name) => String(values[name] ?? ""));

function plain(text: string): string {
  const lowered = [...text.toLowerCase()].map((letter) => PLAIN[letter] ?? letter).join("");
  return lowered.replace(/\b([ap])\.\s?m\b\.?/g, "$1m").replace(/([a-z])-(?=[a-z])/g, "$1 - ");
}

function split(text: string): { zone: string | null; words: string[] } | null {
  let zone: string | null = null;
  const rest: string[] = [];
  for (const raw of text.split(/\s+/).filter(Boolean)) {
    const token = raw.replace(/^[,.;()]+|[,.;()]+$/g, "");
    if (!ZONE.test(token)) rest.push(raw);
    else if (zone !== null) return null;
    else zone = token.includes("/") ? token : token.toUpperCase();
  }
  const words = plain(rest.join(" ")).replace(/,/g, " , ").split(/[\s;()]+/).map((word) => word.replace(/\.+$/, ""));
  return { zone, words: words.filter(Boolean) };
}

function phraseAt(vocabulary: Vocabulary, words: string[], at: number): [Mark, number] | null {
  for (let size = Math.min(LONGEST, words.length - at); size > 0; size -= 1) {
    const phrase = words.slice(at, at + size).filter((word) => word !== "-").join(" ");
    const known = vocabulary.phrases[phrase];
    if (known && words[at + size - 1] !== "-") return [known, size];
  }
  const day = vocabulary.weekdays.findIndex((names) => names.includes(words[at]));
  return day < 0 ? null : [{ kind: "weekday", day }, 1];
}

function wordAt(word: string): Mark[] | null {
  if (word === ",") return [{ kind: "and" }];
  if (word === "-") return [{ kind: "to" }];
  if (/^\d{1,2}$/.test(word)) return [{ kind: "number", n: Number(word) }];
  const ordinal = ORDINAL.exec(word);
  if (ordinal) return [{ kind: "ordinal", n: Number(ordinal[1]) }];
  const time = TIME.exec(word);
  if (!time) return null;
  const read: Mark = { kind: "clock", hour: Number(time[1]), minute: Number(time[2] ?? time[3] ?? 0) };
  return time[4] ? [read, part(time[4] as Part)] : [read];
}

function marksOf(vocabulary: Vocabulary, words: string[]): Mark[] | null {
  const marks: Mark[] = [];
  for (let at = 0; at < words.length; ) {
    const phrase = phraseAt(vocabulary, words, at);
    const read = phrase ? [phrase[0]] : wordAt(words[at]);
    if (!read) return null;
    marks.push(...read);
    at += phrase ? phrase[1] : 1;
  }
  return marks.filter((mark) => mark.kind !== "skip");
}

function hourIn(hour: number, when: Part): number | null {
  if (when === "am") return hour < 1 || hour > 12 ? null : hour % 12;
  if (when === "pm") return hour < 1 || hour > 12 ? null : (hour % 12) + 12;
  if (when === "dawn") return hour <= 6 ? hour : null;
  if (when === "morning") return hour >= 1 && hour <= 11 ? hour : null;
  if (when === "afternoon") return hour >= 1 && hour <= 8 ? hour + 12 : hour >= 12 && hour <= 19 ? hour : null;
  return hour >= 6 && hour <= 11 ? hour + 12 : hour === 12 ? 0 : hour >= 18 && hour <= 23 ? hour : null;
}

function clockAt(vocabulary: Vocabulary, marks: Mark[], at: number): { time: [number, number]; next: number } | null {
  let next = at;
  const told = marks[next]?.kind === "at";
  if (told) next += 1;
  const found = marks[next];
  if (found?.kind !== "clock" && found?.kind !== "number") return null;
  next += 1;
  let [hour, minute, sure] = found.kind === "clock" ? [found.hour, found.minute, true] : [found.n, 0, told && (vocabulary.bareHours || found.n > 12 || found.n === 0)];
  if (found.kind === "number" && marks[next]?.kind === "hours") [next, sure] = [next + 1, true];
  const said = marks[next];
  if (said?.kind === "part") {
    const shifted = hourIn(hour, said.part);
    if (shifted === null) return null;
    [hour, next, sure] = [shifted, next + 1, true];
  }
  return sure && hour >= 0 && hour <= 23 && minute <= 59 ? { time: [hour, minute], next } : null;
}

function every(marks: Mark[], at: number): { minutes: number; hours: number; next: number } | null {
  const counted = marks[at + 1];
  const n = counted?.kind === "number" ? counted.n : 1;
  const next = counted?.kind === "number" ? at + 2 : at + 1;
  const unit = marks[next]?.kind;
  if (unit === "minutes" && n >= 1 && n <= 59 && 60 % n === 0) return { minutes: n, hours: 0, next: next + 1 };
  if (unit === "hours" && n >= 1 && n <= 23 && 24 % n === 0) return { minutes: 0, hours: n, next: next + 1 };
  return null;
}

const joined = (marks: Mark[], at: number, kind: Mark["kind"]) => marks[at]?.kind === "and" && marks[at + 1]?.kind === kind;

function monthDays(marks: Mark[], at: number, kind: "number" | "ordinal"): { days: number[]; next: number } | null {
  const days: number[] = [];
  let next = at;
  for (;;) {
    const mark = marks[next];
    if (mark?.kind !== kind || mark.n < 1 || mark.n > 31) return null;
    days.push(mark.n);
    next += 1;
    if (!joined(marks, next, kind)) return { days, next };
    next += 1;
  }
}

function numbersDays(marks: Mark[], at: number): boolean {
  const mark = marks[at];
  const named = mark.kind === "day" || (mark.kind === "daily" && mark.numbered);
  return named && marks[at + 1]?.kind === "number" && marks[at + 2]?.kind !== "part" && marks[at + 2]?.kind !== "hours";
}

function weekdaysFrom(marks: Mark[], at: number): { days: number[]; next: number } | null {
  const from = marks[at];
  if (from?.kind !== "weekday") return null;
  const to = marks[at + 1]?.kind === "to" ? marks[at + 2] : undefined;
  if (marks[at + 1]?.kind === "to" && to?.kind !== "weekday") return null;
  if (to?.kind !== "weekday") return { days: [from.day], next: at + 1 };
  const days = [from.day];
  for (let day = from.day; day !== to.day; ) days.push((day = (day + 1) % 7));
  return { days, next: at + 3 };
}

function whenOf(vocabulary: Vocabulary, marks: Mark[]): When | null {
  const when: When = { weekdays: [], monthDays: [], daily: false, business: false, time: null, minutes: 0, hours: 0 };
  const timed = () => when.time !== null || when.minutes > 0 || when.hours > 0;
  let monthly = false;
  for (let at = 0; at < marks.length; ) {
    const mark = marks[at];
    if (mark.kind === "weekday") {
      const found = weekdaysFrom(marks, at);
      if (!found) return null;
      when.weekdays.push(...found.days);
      at = found.next;
    } else if (mark.kind === "weekdays" || mark.kind === "business") {
      when.weekdays.push(...(mark.kind === "weekdays" ? mark.days : [1, 2, 3, 4, 5]));
      when.business ||= mark.kind === "business";
      at += 1;
    } else if (mark.kind === "ordinal" || numbersDays(marks, at)) {
      const found = mark.kind === "ordinal" ? monthDays(marks, at, "ordinal") : monthDays(marks, at + 1, "number");
      if (!found || when.monthDays.length > 0) return null;
      when.monthDays = found.days;
      at = found.next;
    } else if (mark.kind === "daily" || mark.kind === "monthly") {
      when.daily ||= mark.kind === "daily";
      monthly ||= mark.kind === "monthly";
      at += 1;
    } else if (mark.kind === "hourly") {
      if (timed()) return null;
      when.hours = 1;
      at += 1;
    } else if (mark.kind === "every" && marks[at + 1]?.kind !== "weekday" && every(marks, at)) {
      const found = every(marks, at);
      if (!found || timed()) return null;
      [when.minutes, when.hours, at] = [found.minutes, found.hours, found.next];
    } else if (mark.kind === "every" && ["weekday", "weekdays", "business"].includes(marks[at + 1]?.kind ?? "")) at += 1;
    else if (mark.kind === "and" && at > 0 && ["weekday", "weekdays", "business"].includes(marks[at + 1]?.kind ?? "") && when.weekdays.length > 0) at += 1;
    else if (mark.kind === "and" && at > 0 && clockAt(vocabulary, marks, at + 1) && !timed()) at += 1;
    else {
      const found = timed() ? null : clockAt(vocabulary, marks, at);
      if (!found) return null;
      [when.time, at] = [found.time, found.next];
    }
  }
  if (monthly && when.monthDays.length === 0) return null;
  when.weekdays = [...new Set(when.weekdays)].sort((left, right) => left - right);
  when.monthDays = [...new Set(when.monthDays)].sort((left, right) => left - right);
  const told = Number(when.weekdays.length > 0) + Number(when.monthDays.length > 0) + Number(when.daily);
  const repeats = when.minutes > 0 || when.hours > 0;
  if (told > 1 || (!repeats && (told === 0 || when.time === null))) return null;
  return when;
}

function span(all: number[]): [number, number] | null {
  const contiguous = all.length > 2 && all.every((day, at) => at === 0 || day === all[at - 1] + 1);
  return contiguous ? [all[0], all[all.length - 1]] : null;
}

function listed(named: (string | number)[], and: string): string {
  return named.length < 2 ? String(named[0]) : `${named.slice(0, -1).join(", ")} ${and} ${named[named.length - 1]}`;
}

function daysSaid(when: When, language: string): string {
  const words = WORDS[language];
  const names = NAMES[language];
  const both = span(when.weekdays);
  if (when.business && when.weekdays.length === 5) return words.business;
  if (when.monthDays.length > 0) return fill(words.month, { day: listed(when.monthDays, words.and) });
  if (when.weekdays.length === 0 || when.weekdays.length === 7) return words.daily;
  if (both) return fill(words.span, { first: names[both[0]], last: names[both[1]] });
  return fill(words.one, { day: listed(when.weekdays.map((day) => names[day]), words.and) });
}

function spoken(when: When, zone: string | null, language: string): Interpreted {
  const words = WORDS[language];
  let [minute, hour, told] = ["0", "*", ""];
  if (when.minutes > 0) [minute, told] = [`*/${when.minutes}`, fill(words.minutes, { n: when.minutes })];
  else if (when.hours > 0) [hour, told] = [`*/${when.hours}`, fill(words.hours, { n: when.hours })];
  else if (when.time) {
    const time = when.time.map((piece) => String(piece).padStart(2, "0")).join(":");
    [hour, minute, told] = [String(when.time[0]), String(when.time[1]), fill(words.at, { time })];
  }
  const both = span(when.weekdays);
  const weekdays = when.weekdays.length === 0 || when.weekdays.length === 7 ? "*" : both ? `${both[0]}-${both[1]}` : when.weekdays.join(",");
  const cron = `${minute} ${hour} ${when.monthDays.join(",") || "*"} * ${weekdays}`;
  const business = when.business && when.weekdays.length === 5;
  return { cron, zone, businessDays: business, summary: `${daysSaid(when, language)} ${told}${zone ? ` (${zone})` : ""}` };
}

export function interpret({ phrase, language }: { phrase?: string; language?: string } = {}): Interpreted | null {
  const asked = String(language ?? "pt").slice(0, 2);
  const code = asked in VOCABULARIES ? asked : "pt";
  const read = split(String(phrase ?? ""));
  if (!read) return null;
  for (const tried of [code, ...Object.keys(VOCABULARIES).filter((other) => other !== code)]) {
    const marks = marksOf(VOCABULARIES[tried], read.words);
    const when = marks && whenOf(VOCABULARIES[tried], marks);
    if (when) return spoken(when, read.zone, code);
  }
  return null;
}
