import { useEffect, useState, useSyncExternalStore } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { GameRoom } from "../types/room";
import { romsFor } from "./emulatorLibrary";
import { emulatorVideoForLaunch } from "./emulatorSettings";
import { logFailure } from "./launchFailure";

/**
 * Assistir à ranked de outro jogador no próprio ShmupX Emulator (modo telespectador): sem vídeo,
 * o motor refaz a partida com os controles de quem joga (Rust `transmissao`).
 * Só a ranked jogada no ShmupX Emulator do PC é transmitida; no MiSTer e na Steam, não.
 * The replay of a ranked run (ranking screen, Rust `replay`) is watched the same way.
 */

/** Quem da sala está transmitindo a ranked agora (consultado a cada 15 s enquanto a sala está aberta). */
export function useActiveCasts(room: GameRoom): Set<string> {
  const [uids, setUids] = useState<Set<string>>(() => new Set());
  const roms = romsFor(room).join(" ");
  useEffect(() => {
    if (!isTauri()) return;
    let cancelled = false;
    const check = () => invoke<string[]>("transmissao_ativas", { roms: roms.split(" ").filter(Boolean) })
      .then((list) => { if (!cancelled) setUids((old) => sameSet(old, list) ? old : new Set(list)); })
      .catch(() => undefined);
    void check();
    const timer = window.setInterval(check, 15_000);
    return () => { cancelled = true; window.clearInterval(timer); };
  }, [roms]);
  return uids;
}

function sameSet(a: Set<string>, list: string[]) {
  return a.size === list.length && list.every((x) => a.has(x));
}

/** O que impediu de assistir, do ponto de vista de quem assiste. */
export type WatchProblem = "game-open" | "not-casting" | "starting" | "offline" | "rom-missing" | "version" | "rom-different" | "desync" | "failed" | "unavailable";

/** A match being played now (room) or the replay of a run (ranking). */
export type WatchKind = "live" | "replay";

export interface WatchState {
  roomId: string;
  kind: WatchKind;
  uid: string;
  name: string;
  game: string;
  /** opening: abrindo; waiting: janela aberta, esperando a partida; watching: ao vivo; catchup: alcançando;
   *  buffering: conexão lenta; ended: quem joga terminou; problem: não deu. */
  status: "opening" | "waiting" | "watching" | "catchup" | "buffering" | "ended" | "problem";
  pid?: number;
  problem?: WatchProblem;
  /** ROM que falta para assistir (problem rom-missing). */
  rom?: string;
}

let state: WatchState | null = null;
const listeners = new Set<() => void>();
function set(next: WatchState | null) {
  state = next;
  listeners.forEach((listener) => listener());
}
const subscribe = (listener: () => void) => { listeners.add(listener); return () => { listeners.delete(listener); }; };

/** A partida assistida agora (ou o último problema), para o aviso da sala. */
export function useWatchState(): WatchState | null {
  return useSyncExternalStore(subscribe, () => state);
}

/** The live match being watched now: shown to its player as one more spectator. */
export function useWatchedPlayer(): { roomId: string; uid: string } | null {
  const watch = useWatchState();
  const watching = watch && watch.kind === "live" && watch.status !== "ended" && watch.status !== "problem";
  return watching ? { roomId: watch.roomId, uid: watch.uid } : null;
}

export function dismissWatch() {
  set(null);
}

/** Erro do Rust (`ASSISTIR_*`) para o problema mostrado ao jogador. */
function problemOf(error: unknown): { problem: WatchProblem; rom?: string } {
  const text = String(error);
  if (text.startsWith("ASSISTIR_NAO_TRANSMITE")) return { problem: "not-casting" };
  if (text.startsWith("REPLAY_UNAVAILABLE")) return { problem: "unavailable" };
  if (text.startsWith("ASSISTIR_COMECANDO")) return { problem: "starting" };
  if (text.startsWith("ASSISTIR_SEM_CONEXAO")) return { problem: "offline" };
  if (text.startsWith("ASSISTIR_SEM_ROM:")) return { problem: "rom-missing", rom: text.slice("ASSISTIR_SEM_ROM:".length) };
  if (text.includes("atualize o ShmupX Client")) return { problem: "version" };
  return { problem: "failed" };
}

/** Abre a partida de `player` no ShmupX Emulator deste PC, em janela. */
export function watchMatch(room: GameRoom, player: { uid: string; name: string }) {
  return openViewer(room, player, "live", () => invoke<number>("transmissao_assistir", {
    uid: player.uid,
    roms: romsFor(room),
    motorVideo: emulatorVideoForLaunch(),
  }));
}

/** Plays the replay of ranked run `runId` of `player` in this PC's ShmupX Emulator, in a window. */
export function watchReplay(room: GameRoom, player: { uid: string; name: string }, runId: string) {
  return openViewer(room, player, "replay", () => invoke<number>("replay_watch", {
    runId,
    roms: romsFor(room),
    motorVideo: emulatorVideoForLaunch(),
  }));
}

async function openViewer(room: GameRoom, player: { uid: string; name: string }, kind: WatchKind, launch: () => Promise<number>) {
  if (state && state.status === "opening") return;
  const opening: WatchState = { roomId: room.id, kind, uid: player.uid, name: player.name, game: room.title, status: "opening" };
  set(opening);
  try {
    const pid = await launch();
    if (state === opening) set({ ...opening, status: "waiting", pid });
  } catch (error) {
    const { problem, rom } = problemOf(error);
    if (problem === "failed") logFailure("assistir", String(error));
    set({ ...opening, status: "problem", problem, rom });
  }
}

/** Não dá para assistir (ex.: o próprio jogo aberto): mostra o motivo sem abrir nada. */
export function showWatchProblem(room: GameRoom, player: { uid: string; name: string }, problem: WatchProblem, kind: WatchKind = "live") {
  set({ roomId: room.id, kind, uid: player.uid, name: player.name, game: room.title, status: "problem", problem });
}

/** Fecha a janela da partida assistida. */
export function stopWatching() {
  void invoke("transmissao_parar_assistir").catch(() => undefined);
  set(null);
}

interface CastEvent { pid: number; evento: { event?: string; reason?: string } }

// Events of the viewer's engine (`SHMUPX_BROADCAST`): the room notice follows the match.
if (isTauri()) {
  void listen<CastEvent>("transmissao://evento", ({ payload }) => {
    if (!state || state.pid !== payload.pid) return;
    const event = payload.evento.event;
    if (event === "playing" || event === "live") set({ ...state, status: "watching" });
    else if (event === "catching_up") set({ ...state, status: "catchup" });
    else if (event === "buffering") set({ ...state, status: "buffering" });
    else if (event === "ended") set({ ...state, status: "ended" });
    else if (event === "summary") { if (state.status !== "problem") set(null); }
    else if (event === "desync") set({ ...state, status: "problem", problem: "desync" });
    else if (event === "error") {
      const reason = payload.evento.reason ?? "";
      const problem: WatchProblem =
        reason === "version_mismatch" || reason === "start_state_mismatch" || reason === "options_mismatch" || reason === "no_start_state" ? "version"
        : reason === "rom_mismatch" || reason === "game_mismatch" ? "rom-different"
        : "failed";
      if (problem === "failed") logFailure("assistir", `motor: ${reason}`);
      set({ ...state, status: "problem", problem });
    }
  });
}
