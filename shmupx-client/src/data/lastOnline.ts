/** "Last online" the way Steam writes it: one unit, except a single day, which also tells the hours. */
export type TimeUnit = "minute" | "hour" | "day" | "week" | "month" | "year";
export interface TimePart { unit: TimeUnit; count: number }

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

export function lastOnlineParts(elapsedMs: number): TimePart[] {
  const elapsed = Math.max(0, elapsedMs);
  const part = (unit: TimeUnit, size: number): TimePart => ({ unit, count: Math.max(1, Math.floor(elapsed / size)) });
  if (elapsed < HOUR) return [part("minute", MINUTE)];
  if (elapsed < DAY) return [part("hour", HOUR)];
  if (elapsed < 2 * DAY) {
    const hours = Math.floor((elapsed - DAY) / HOUR);
    return hours > 0 ? [part("day", DAY), { unit: "hour", count: hours }] : [part("day", DAY)];
  }
  if (elapsed < 7 * DAY) return [part("day", DAY)];
  if (elapsed < 30 * DAY) return [part("week", 7 * DAY)];
  if (elapsed < 365 * DAY) return [part("month", 30 * DAY)];
  return [part("year", 365 * DAY)];
}

/** i18n keys of each unit: singular and plural. */
export const TIME_UNIT_KEYS: Record<TimeUnit, [string, string]> = {
  minute: ["{n} minuto", "{n} minutos"],
  hour: ["{n} hora", "{n} horas"],
  day: ["{n} dia", "{n} dias"],
  week: ["{n} semana", "{n} semanas"],
  month: ["{n} mês", "{n} meses"],
  year: ["{n} ano", "{n} anos"],
};

export function lastOnlineText(elapsedMs: number, t: (key: string, values?: Record<string, string>) => string): string {
  const parts = lastOnlineParts(elapsedMs).map(({ unit, count }) => t(TIME_UNIT_KEYS[unit][count === 1 ? 0 : 1], { n: String(count) }));
  const time = parts.length === 2 ? t("{first} e {second}", { first: parts[0], second: parts[1] }) : parts[0];
  return t("Online há {time}", { time });
}
