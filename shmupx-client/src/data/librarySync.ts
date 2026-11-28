import { useEffect, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import type { GameRoom } from "../types/room";
import { autoImportSteam } from "./steamLibrary";
import { autoImportEmulator, setPublishedRooms } from "./emulatorLibrary";

/**
 * Importação automática das bibliotecas a cada login (inclusive ao abrir o Client já logado): os
 * jogos instalados na Steam e os ROMs deste PC (pasta escolhida, `roms` do Client e Fightcade). O
 * MiSTer fica de fora: é lido só ao conectar e no Atualizar de Importe os seus jogos. O estado vai
 * para a barra de baixo do Client.
 */
export interface LibrarySyncState {
  running: boolean;
  /** Quando terminou a última atualização. */
  finishedAt: number | null;
  /** Jogos instalados na Steam; `null` = sem Steam neste PC; `"off"` = o jogador desconectou. */
  steam: number | null | "off";
  /** ROMs deste PC; `null` = sem ROMs; `"off"` = o jogador desconectou o emulador. */
  emulator: number | null | "off";
}

const EVENT = "shmupx:library-sync";
let state: LibrarySyncState = { running: false, finishedAt: null, steam: null, emulator: null };
let running: Promise<void> | null = null;

function publish(next: LibrarySyncState) {
  state = next;
  window.dispatchEvent(new CustomEvent(EVENT, { detail: next }));
}

/** Lê de novo Steam e ROMs. Uma chamada durante outra em andamento espera a mesma. */
export function runLibrarySync(rooms: GameRoom[]): Promise<void> {
  if (!isTauri()) return Promise.resolve();
  setPublishedRooms(rooms);
  if (running) return running;
  publish({ ...state, running: true });
  running = (async () => {
    const [steam, emulator] = await Promise.all([
      autoImportSteam().catch((error) => { console.warn("Steam: falha na importação automática:", error); return null; }),
      autoImportEmulator().catch((error) => { console.warn("ROMs: falha na importação automática:", error); return null; }),
    ]);
    publish({ running: false, finishedAt: Date.now(), steam, emulator });
  })().finally(() => { running = null; });
  return running;
}

/** Estado da importação automática, atualizado em todas as telas. */
export function useLibrarySync(): LibrarySyncState {
  const [current, setCurrent] = useState(state);
  useEffect(() => {
    const onChange = (event: Event) => setCurrent((event as CustomEvent<LibrarySyncState>).detail);
    window.addEventListener(EVENT, onChange);
    setCurrent(state);
    return () => window.removeEventListener(EVENT, onChange);
  }, []);
  return current;
}
