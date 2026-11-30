import { expect, test } from "bun:test";

import { interpret } from "./interpret.ts";

const cron = (phrase: string) => interpret({ phrase, language: "pt-BR" })?.cron ?? null;

test("a weekday, an hour and a zone come back as a cron to confirm", () => {
  expect(interpret({ phrase: "toda segunda 9h America/Sao_Paulo", language: "pt-BR" })).toEqual({
    cron: "0 9 * * 1",
    zone: "America/Sao_Paulo",
    businessDays: false,
    summary: "Toda segunda às 09:00 (America/Sao_Paulo)",
  });
  expect(interpret({ phrase: "toda segunda 9h", language: "en" })?.summary).toBe("Every Monday at 09:00");
});

test("the common phrases become crons", () => {
  const phrases: [string, string][] = [
    ["Toda segunda-feira às 9h30", "30 9 * * 1"],
    ["todo dia às 8h", "0 8 * * *"],
    ["todos os dias 07:15", "15 7 * * *"],
    ["diariamente ao meio-dia", "0 12 * * *"],
    ["de segunda a sexta às 18h", "0 18 * * 1-5"],
    ["toda segunda e quarta às 10h", "0 10 * * 1,3"],
    ["toda sexta às 5 da tarde", "0 17 * * 5"],
    ["todo dia 5 às 9h", "0 9 5 * *"],
    ["dia 1 de cada mês às 7h", "0 7 1 * *"],
    ["no fim de semana às 10h", "0 10 * * 0,6"],
    ["a cada 15 minutos", "*/15 * * * *"],
    ["a cada hora", "0 */1 * * *"],
    ["a cada 2 horas de segunda a sexta", "0 */2 * * 1-5"],
    ["aos sábados à meia-noite UTC", "0 0 * * 6"],
  ];
  for (const [phrase, wanted] of phrases) expect([phrase, cron(phrase)]).toEqual([phrase, wanted]);
  const business = interpret({ phrase: "dias úteis às 9h", language: "pt-BR" });
  expect([business?.cron, business?.businessDays]).toEqual(["0 9 * * 1-5", true]);
});

test("a phrase without a time or a day is not guessed", () => {
  for (const phrase of ["toda segunda", "às 9h", "quando der", "toda segunda às 25h", "a cada 90 minutos", ""]) {
    expect([phrase, cron(phrase)]).toEqual([phrase, null]);
  }
});
