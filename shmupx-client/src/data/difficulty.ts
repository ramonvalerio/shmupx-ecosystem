import { useSyncExternalStore } from "react";

export type Difficulty = "easy" | "normal" | "hard";

export const DIFFICULTIES: { id: Difficulty; label: string }[] = [
  { id: "easy", label: "EASY" },
  { id: "normal", label: "NORMAL" },
  { id: "hard", label: "HARD" },
];

// Each difficulty is its own ranking table and its own ranked start state (Aero Fighters 2: LEVEL-1,
// LEVEL-4 and LEVEL-8). Only NORMAL is playable until the other states and tables exist.
const RELEASED: Record<Difficulty, boolean> = { easy: false, normal: true, hard: false };

/** HARD also needs the player's own 1CC on the game, so callers only load clears once it is released. */
export const HARD_RELEASED = RELEASED.hard;

/** Why a difficulty cannot be chosen, or `null` when it can. */
export function difficultyBlock(difficulty: Difficulty, hasOneCredit: boolean): "soon" | "needs-clear" | null {
  if (!RELEASED[difficulty]) return "soon";
  return difficulty === "hard" && !hasOneCredit ? "needs-clear" : null;
}

/** Tooltip of a blocked difficulty (translated by the caller). */
export function difficultyHint(difficulty: Difficulty, hasOneCredit: boolean): string | undefined {
  const block = difficultyBlock(difficulty, hasOneCredit);
  if (block === null) return undefined;
  if (difficulty !== "hard") return "Em breve";
  return block === "soon" ? "Em breve. O modo HARD libera depois do seu 1CC neste jogo." : "O modo HARD libera depois do seu 1CC neste jogo.";
}

// The match choice, shared by the game room and the Collection panel and remembered across sessions.
const KEY = "shmupx.client.difficulty.v1";
const listeners = new Set<() => void>();
let unsaved: Difficulty | null = null;

function readDifficulty(): Difficulty {
  if (unsaved) return unsaved;
  let saved: string | null = null;
  try { saved = localStorage.getItem(KEY); } catch { /* no storage: use the default */ }
  return DIFFICULTIES.find((d) => d.id === saved && RELEASED[d.id])?.id ?? "normal";
}

export function setDifficulty(next: Difficulty) {
  try {
    localStorage.setItem(KEY, next);
    unsaved = null;
  } catch {
    unsaved = next; // kept for this session only
  }
  listeners.forEach((listener) => listener());
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

export function useDifficulty(): Difficulty {
  return useSyncExternalStore(subscribe, readDifficulty);
}
