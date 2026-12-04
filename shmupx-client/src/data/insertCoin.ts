import { invoke } from "@tauri-apps/api/core";
import { doc, getDoc } from "firebase/firestore";
import { db } from "../auth/firebase";
import type { GameMode, GameRoom } from "../types/room";
import { readEmulatorControls } from "./emulatorControls";
import { romsFor, systemFor } from "./emulatorLibrary";
import { emulatorVideoForLaunch } from "./emulatorSettings";
import { eventRunning, findEvent, reloadEvents } from "./events";
import { caravanSecondsOf, setPendingRunEvent, setPendingRunMode } from "./gameModes";
import { tossCoin } from "./coinSpin";
import { logFailure } from "./launchFailure";
import { rankedLaunchFields } from "./playerCard";
import { blocksLaunch, getAccountPlaying } from "./playing";
import { INITIAL_CREDITS } from "./useWallet";

/** The latest ranked match opened in the ShmupX Emulator: what the next one needs to be the same. */
export interface RankedMatch {
  pid: number;
  gameId: string;
  /** Run mode as sent to the backend (`highscore`, `caravan-classic`). */
  mode: string | null;
  eventId: string | null;
}

/** Survives an interface reload while the result screen is still open. */
const KEY = "shmupx.client.rankedMatch.v1";

export function rememberRankedMatch(match: RankedMatch) {
  try { sessionStorage.setItem(KEY, JSON.stringify(match)); } catch { /* coin on the result screen is ignored */ }
}

function rankedMatch(pid: number): RankedMatch | null {
  try {
    const match = JSON.parse(sessionStorage.getItem(KEY) ?? "null") as RankedMatch | null;
    return match?.pid === pid ? match : null;
  } catch {
    return null;
  }
}

/** Credits left; `null` when they cannot be read (offline): the match is then allowed, as from the coin. */
async function creditsLeft(uid: string): Promise<number | null> {
  try {
    const value = (await getDoc(doc(db, "wallets", uid))).data()?.balance;
    return typeof value === "number" ? value : INITIAL_CREDITS;
  } catch (error) {
    console.warn("insert coin: failed to read the wallet:", error);
    return null;
  }
}

/** Spins the coin over the result screen and returns when it lands. `false`: the player closed the match meanwhile. */
async function spinCoin(pid: number): Promise<boolean> {
  try {
    return await invoke<boolean>("emulator_spin_coin", { pid });
  } catch (error) {
    console.warn("insert coin: failed to spin the coin:", error);
    return true;
  }
}

let replaying = false;

/**
 * Coin pressed on the result screen of ranked match `pid`: the same game, mode and event again, from
 * the ranked start state (the Press Start screen), in the same window. It goes through the usual
 * launch, so the new run spends a credit; the coin spins over the result screen first, and on the
 * Client too. `onLaunch` runs right before the game reopens. Returns the message for the player when
 * it cannot start.
 */
export async function replayRankedMatch(uid: string, room: GameRoom, pid: number, onLaunch: () => void): Promise<string | null> {
  const match = rankedMatch(pid);
  if (!match || match.gameId !== room.id || replaying) return null;
  replaying = true;
  try {
    const open = getAccountPlaying();
    if (blocksLaunch(open, "ranked") && !(open.device === "pc" && open.platform === "emulator")) {
      return "Já há outro jogo valendo ranking aberto na sua conta.";
    }
    const credits = await creditsLeft(uid);
    if (credits !== null && credits < 1) return "Sem fichas para jogar de novo.";
    if (match.eventId) {
      await reloadEvents();
      const event = findEvent(match.eventId);
      if (!event || !eventRunning(event)) return "O evento já terminou.";
    }
    const mode: GameMode = match.mode?.startsWith("caravan") ? "caravan" : "highscore";
    tossCoin();
    const [rankedFields, stillOpen] = await Promise.all([rankedLaunchFields(caravanSecondsOf(room), mode === "caravan", true), spinCoin(pid)]);
    // Closing the game during the spin cancels the new match: no credit is spent.
    if (!stillOpen) return null;
    setPendingRunMode(room.id, mode);
    setPendingRunEvent(room.id, match.eventId);
    onLaunch();
    await invoke("inicializar_jogo_emulador", { jogoId: room.id, roms: romsFor(room), sistema: systemFor(room), treino: false, janela: false, motorVideo: emulatorVideoForLaunch(), motorControles: readEmulatorControls(),
      ...rankedFields });
    return null;
  } catch (error) {
    logFailure("emulador", error);
    return "Não foi possível começar outra partida. Volte ao ShmupX e jogue pela ficha.";
  } finally {
    replaying = false;
  }
}
