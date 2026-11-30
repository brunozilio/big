import { expect, test } from "bun:test";

import { interpret } from "./interpret.ts";

const read = (phrase: string, language: string) => interpret({ phrase, language })?.cron ?? null;

function all(language: string, phrases: [string, string | null][]) {
  for (const [phrase, wanted] of phrases) expect([phrase, read(phrase, language)]).toEqual([phrase, wanted]);
}

test("a weekday, an hour and a zone come back as a cron to confirm, said in the language of the person", () => {
  expect(interpret({ phrase: "toda segunda 9h America/Sao_Paulo", language: "pt-BR" })).toEqual({ cron: "0 9 * * 1", zone: "America/Sao_Paulo", businessDays: false, summary: "Toda segunda às 09:00 (America/Sao_Paulo)" });
  expect(interpret({ phrase: "every Monday 9am America/New_York", language: "en" })).toEqual({ cron: "0 9 * * 1", zone: "America/New_York", businessDays: false, summary: "Every Monday at 09:00 (America/New_York)" });
  expect(interpret({ phrase: "cada lunes 9h America/Bogota", language: "es" })).toEqual({ cron: "0 9 * * 1", zone: "America/Bogota", businessDays: false, summary: "Cada lunes a las 09:00 (America/Bogota)" });
  expect(interpret({ phrase: "toda segunda 9h", language: "en" })?.summary).toBe("Every Monday at 09:00");
  expect(interpret({ phrase: "every day at 9:30 utc", language: "en" })?.zone).toBe("UTC");
});

test("portuguese", () => {
  all("pt-BR", [
    ["Toda segunda-feira às 9h30", "30 9 * * 1"],
    ["todo dia às 8h", "0 8 * * *"],
    ["todos os dias 07:15", "15 7 * * *"],
    ["diariamente ao meio-dia", "0 12 * * *"],
    ["de segunda a sexta às 18h", "0 18 * * 1-5"],
    ["de segunda à sexta às 18h", "0 18 * * 1-5"],
    ["toda segunda e quarta às 10h", "0 10 * * 1,3"],
    ["segunda, quarta e sexta às 10", "0 10 * * 1,3,5"],
    ["sexta a segunda às 10h", "0 10 * * 0,1,5,6"],
    ["toda sexta às 5 da tarde", "0 17 * * 5"],
    ["todo dia às 9 da noite", "0 21 * * *"],
    ["todo dia 5 às 9h", "0 9 5 * *"],
    ["dia 1 de cada mês às 7h", "0 7 1 * *"],
    ["dias 1 e 15 às 9h", "0 9 1,15 * *"],
    ["no fim de semana às 10h", "0 10 * * 0,6"],
    ["a cada 15 minutos", "*/15 * * * *"],
    ["a cada hora", "0 */1 * * *"],
    ["a cada 2 horas de segunda a sexta", "0 */2 * * 1-5"],
    ["aos sábados à meia-noite UTC", "0 0 * * 6"],
    ["todo dia às 9 horas", "0 9 * * *"],
    ["todo dia 5 da tarde", "0 17 * * *"],
  ]);
});

test("english", () => {
  all("en", [
    ["every Monday at 9am", "0 9 * * 1"],
    ["Mondays 9 pm", "0 21 * * 1"],
    ["every day at 9:30", "30 9 * * *"],
    ["daily at 12 a.m.", "0 0 * * *"],
    ["daily at 12pm", "0 12 * * *"],
    ["every day at noon", "0 12 * * *"],
    ["Saturdays at midnight", "0 0 * * 6"],
    ["monday to friday 18h", "0 18 * * 1-5"],
    ["Mon-Fri at 9am", "0 9 * * 1-5"],
    ["every Monday, Wednesday and Friday at 5:30 pm", "30 17 * * 1,3,5"],
    ["weekdays at 8 in the morning", "0 8 * * 1-5"],
    ["weekends at 10am", "0 10 * * 0,6"],
    ["on the 5th of every month at 9am", "0 9 5 * *"],
    ["monthly on the 1st and 15th at 7am", "0 7 1,15 * *"],
    ["day 5 of each month at 17:00", "0 17 5 * *"],
    ["every 15 minutes", "*/15 * * * *"],
    ["daily 5 pm", "0 17 * * *"],
    ["hourly", "0 */1 * * *"],
    ["every 2 hours monday through friday", "0 */2 * * 1-5"],
  ]);
});

test("spanish", () => {
  all("es", [
    ["cada lunes a las 9", "0 9 * * 1"],
    ["todos los lunes y miércoles a las 9:30", "30 9 * * 1,3"],
    ["todos los días a las 8h", "0 8 * * *"],
    ["a diario al mediodía", "0 12 * * *"],
    ["de lunes a viernes a las 6 de la tarde", "0 18 * * 1-5"],
    ["los sábados a medianoche", "0 0 * * 6"],
    ["los viernes a las 9 pm", "0 21 * * 5"],
    ["el día 5 de cada mes a las 9 de la mañana", "0 9 5 * *"],
    ["los días 1 y 15 a las 7h", "0 7 1,15 * *"],
    ["los fines de semana a las 10h", "0 10 * * 0,6"],
    ["entre semana a las 8h", "0 8 * * 1-5"],
    ["cada 15 minutos", "*/15 * * * *"],
    ["cada hora", "0 */1 * * *"],
    ["cada 2 horas de lunes a viernes", "0 */2 * * 1-5"],
  ]);
});

test("business days are told apart from monday to friday", () => {
  for (const [phrase, language] of [["dias úteis às 9h", "pt-BR"], ["every business day at 9am", "en"], ["días hábiles a las 9h", "es"]]) {
    const found = interpret({ phrase, language });
    expect([phrase, found?.cron, found?.businessDays]).toEqual([phrase, "0 9 * * 1-5", true]);
  }
  expect(interpret({ phrase: "weekdays 9am", language: "en" })?.businessDays).toBe(false);
});

test("what is not fully understood is not guessed", () => {
  const unclear: Record<string, string[]> = {
    "pt-BR": ["toda segunda", "às 9h", "quando der", "toda segunda às 25h", "a cada 90 minutos", "a cada 45 minutos", "a cada 7 horas", "a cada 3 dias", "toda segunda às 9h exceto feriados", "toda segunda às 9h e 18h", "segunda semana do mês às 9h", "todo dia 5 e toda segunda às 9h", "toda segunda às 1 da noite", "a cada 2 horas a partir das 9h", "mensalmente às 9h", "dia 40 às 9h", "toda segunda às 9h60", ""],
    en: ["every Monday", "at 9am", "every Monday at 9", "every other Monday at 9am", "first Monday of the month at 9am", "every Monday at 13pm", "every Monday at 9am and 6pm", "every Monday at 9am EST", "every 3 days at 9am", "every Monday at 9am UTC America/New_York", "every 2 hours from 9am to 6pm", "every month at 9am", "every day 5 at 9am", "monday to at 9am", "every Monday at 9am unless it rains"],
    es: ["cada lunes", "a las 9", "cada lunes a las 25", "cada lunes a las 9 y media", "cada dos lunes a las 9", "primer lunes de cada mes a las 9", "cada lunes a las 9 y a las 18", "cada 3 días a las 9"],
  };
  for (const [language, phrases] of Object.entries(unclear)) all(language, phrases.map((phrase) => [phrase, null]));
});
