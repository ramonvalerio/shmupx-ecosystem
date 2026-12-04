/**
 * Self-recovery for a sign-in that never settles.
 *
 * Seen in production: the browser consent and the code exchange succeed, then the Firebase step (or
 * the session storage behind it) hangs without resolving or rejecting. Every later attempt queues
 * behind it, and only reopening the app helps. So each step has a deadline; on a stall the interface
 * reloads itself and, when needed, stops using IndexedDB ("safe storage").
 */

export type AuthStep = "browser" | "sign-in" | "startup" | "profile";
export type StallStep = Exclude<AuthStep, "browser">;
export type RecoveryPlan = "reload" | "reload-safe-storage" | "give-up";

/** The Rust side gives up on the browser after 5 minutes; this only covers a call that never returns. */
export const BROWSER_DEADLINE_MS = 330_000;
/** Above the 30 s network timeout of Firebase Auth: a slow network reports its own error first. */
export const SIGN_IN_DEADLINE_MS = 40_000;
export const STARTUP_DEADLINE_MS = 45_000;
export const PROFILE_DEADLINE_MS = 45_000;

export const STUCK_MESSAGE = "Não conseguimos concluir a entrada. Feche o ShmupX por completo (inclusive o ícone perto do relógio) e abra de novo.";
export const RECOVERED_MESSAGE = "A entrada demorou demais e o ShmupX se recuperou sozinho. Entre de novo.";
export const BROWSER_TIMEOUT_MESSAGE = "O navegador não respondeu. Tente entrar de novo.";

const SAFE_STORAGE_KEY = "shmupx.client.auth.safeStorage";
const STALLS_KEY = "shmupx.client.auth.stalls";
const TRAIL_KEY = "shmupx.client.auth.trail";
const NOTICE_KEY = "shmupx.client.auth.notice";
const STALL_WINDOW_MS = 30 * 60_000;
const TRAIL_LIMIT = 60;

export class AuthStallError extends Error {
  readonly step: AuthStep;
  constructor(step: AuthStep) {
    super(step === "browser" ? BROWSER_TIMEOUT_MESSAGE : STUCK_MESSAGE);
    this.name = "AuthStallError";
    this.step = step;
  }
}

/** Rejects with `AuthStallError` when `work` has not settled in time. */
export function withDeadline<T>(work: Promise<T>, ms: number, step: AuthStep): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const timer = setTimeout(() => reject(new AuthStallError(step)), ms);
    work.then(
      (value) => { clearTimeout(timer); resolve(value); },
      (error: unknown) => { clearTimeout(timer); reject(error); },
    );
  });
}

function read(key: string): unknown {
  try { return JSON.parse(localStorage.getItem(key) ?? "null"); } catch { return null; }
}

function write(key: string, value: unknown): boolean {
  try { localStorage.setItem(key, JSON.stringify(value)); return true; } catch { return false; }
}

/** Technical trail of the sign-in steps, kept across reloads. Never receives tokens or e-mails. */
export function logAuthStep(step: string, detail = "") {
  const line = `${new Date().toISOString()} ${step}${detail ? ` ${detail}` : ""}`;
  console.info(`[auth] ${line}`);
  const trail = read(TRAIL_KEY);
  write(TRAIL_KEY, [...(Array.isArray(trail) ? trail : []), line].slice(-TRAIL_LIMIT));
}

export function authTrail(): string {
  const trail = read(TRAIL_KEY);
  return Array.isArray(trail) ? trail.join("\n") : "";
}

/** Error code or name only: messages may carry personal data. */
export function errorTag(error: unknown): string {
  if (typeof error !== "object" || error === null) return typeof error;
  const { code, name } = error as { code?: unknown; name?: unknown };
  return typeof code === "string" ? code : typeof name === "string" ? name : "unknown";
}

export function usesSafeStorage(): boolean { return read(SAFE_STORAGE_KEY) === true; }

/**
 * What to do about a stall, given how many happened recently. A stuck sign-in already points at the
 * storage; at startup or while loading the profile a plain reload comes first, which keeps the saved
 * session. The third stall in a row stops reloading, so there is never a reload loop.
 */
export function planRecovery(step: StallStep, recentStalls: number): RecoveryPlan {
  if (recentStalls >= 2) return "give-up";
  return step === "sign-in" || recentStalls === 1 ? "reload-safe-storage" : "reload";
}

/** Records the stall and prepares the next load. The caller reloads unless the plan is `give-up`. */
export function prepareRecovery(step: StallStep, now = Date.now()): RecoveryPlan {
  const saved = read(STALLS_KEY);
  const recent = (Array.isArray(saved) ? saved : []).filter((at): at is number => typeof at === "number" && now - at < STALL_WINDOW_MS);
  let plan = planRecovery(step, recent.length);
  // Without a place to count the stalls there is no loop protection: do not reload.
  if (!write(STALLS_KEY, [...recent, now])) plan = "give-up";
  if (plan === "reload-safe-storage" && !write(SAFE_STORAGE_KEY, true)) plan = "give-up";
  logAuthStep("stall", `step=${step} recent=${recent.length} plan=${plan}`);
  if (plan !== "give-up") {
    try { sessionStorage.setItem(NOTICE_KEY, "1"); } catch { /* the reload still helps, just silently */ }
  }
  return plan;
}

/** A session got all the way in: the next stall starts counting from zero. */
export function clearStalls() {
  try { localStorage.removeItem(STALLS_KEY); } catch { /* nothing to clear */ }
}

/** The message for the screen that comes after a recovery reload, once. */
export function takeRecoveryNotice(): string | undefined {
  try {
    if (!sessionStorage.getItem(NOTICE_KEY)) return undefined;
    sessionStorage.removeItem(NOTICE_KEY);
    return RECOVERED_MESSAGE;
  } catch { return undefined; }
}
