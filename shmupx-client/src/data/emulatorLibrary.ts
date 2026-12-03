import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import type { GameRoom } from "../types/room";
import { romListVersion, romsFor, setRomList, subscribeRomList, systemFor, type RomEntry } from "./emulatorRoms";
import { finishRomDownload, openRomDownload } from "./romDownload";

export { romsFor, systemFor };

/**
 * Biblioteca do ShmupX Emulator: os ROMs `.zip` que o jogador tem. "Ter o jogo" no
 * emulador = ter o ROM (como no Client antigo); a ligação jogo ↔ ROM é o `roms.json` (`emulatorRoms.ts`).
 */

export interface EmulatorLibrary {
  /** Pasta em que os ROMs foram lidos. */
  root: string;
  roms: string[];
  importedAt: number;
}

const KEY = "shmupx.client.emulatorLibrary.v1";
/** O jogador desconectou o emulador: o Client não importa sozinho até ele importar de novo. */
const OFF_KEY = "shmupx.client.emulatorLibrary.off.v1";
const EVENT = "shmupx:emulator-library";

export function readEmulatorLibrary(): EmulatorLibrary | null {
  try {
    const value = JSON.parse(localStorage.getItem(KEY) ?? "null") as EmulatorLibrary | null;
    return value && Array.isArray(value.roms) ? { root: String(value.root ?? ""), roms: value.roms.filter((r) => typeof r === "string"), importedAt: Number(value.importedAt) || 0 } : null;
  } catch {
    return null;
  }
}

export function publish(value: EmulatorLibrary | null) {
  try {
    if (value) { localStorage.setItem(KEY, JSON.stringify(value)); localStorage.removeItem(OFF_KEY); }
    else localStorage.removeItem(KEY);
  } catch { /* fica só nesta sessão */ }
  window.dispatchEvent(new CustomEvent(EVENT, { detail: value }));
}

function saveScan(scan: EmulatorScan) {
  publish({ root: scan.root ?? "", roms: scan.roms, importedAt: Date.now() });
}

/** O jogador desconectou o emulador (a importação automática está parada até ele importar de novo). */
export function emulatorOff() {
  try { return localStorage.getItem(OFF_KEY) !== null; } catch { return false; }
}

/** Desconecta o emulador (botão Desconectar): esquece os ROMs e para a importação automática. */
function disconnectEmulator() {
  try { localStorage.setItem(OFF_KEY, "1"); } catch { /* vale só nesta sessão */ }
  publish(null);
}

/** Resultado da leitura dos ROMs (Rust `BibliotecaEmulador`). */
export interface EmulatorScan {
  found: boolean;
  /** Pasta dos ROMs. */
  root?: string | null;
  roms: string[];
  /** O ShmupX Emulator está nesta instalação: dá para abrir jogos, não só ler os ROMs. */
  emulador?: boolean;
}

/** Lê os ROMs da pasta `roms` (só no app desktop). */
export async function scanEmulator(): Promise<EmulatorScan> {
  if (!isTauri()) return { found: false, roms: [] };
  return invoke("emulador_biblioteca");
}

/** Resultado do download automático dos ROMs (Rust `ResultadoDownload`). */
export interface RomDownload {
  baixados: string[];
  falhas: string[];
  em_andamento: boolean;
  /** A pasta `roms` não tem `roms.json`: nada a baixar. */
  sem_lista?: boolean;
}

/** Lê de novo o `roms.json` da pasta `roms` (id do jogo → ROM); o jogador pode ter editado. */
export async function loadRomList(): Promise<void> {
  if (!isTauri()) return;
  setRomList(await invoke<Record<string, RomEntry>>("emulador_lista_roms"));
}

/** Muda (re-renderiza) quando a lista do `roms.json` muda. */
export function useRomList() {
  return useSyncExternalStore(subscribeRomList, romListVersion);
}

/**
 * Baixa para a pasta `roms` os ROMs dos jogos do `roms.json` dela que faltam (e o que eles exigem,
 * como a BIOS). Se baixou algum, lê os ROMs de novo e atualiza a biblioteca: os jogos ganham cor na
 * coleção.
 */
export async function downloadMissingRoms(): Promise<RomDownload> {
  if (!isTauri()) return { baixados: [], falhas: [], em_andamento: false };
  const result = await invoke<RomDownload>("emulador_baixar_roms");
  if (result.falhas.length > 0) console.warn("ROMs: não deu para baixar:", result.falhas.join(", "));
  if (result.baixados.length > 0 && !emulatorOff()) {
    const scan = await scanEmulator();
    if (scan.found) saveScan(scan);
  }
  return result;
}

/** Baixa os ROMs que faltam (`roms.json`), lê de novo os ROMs e guarda o resultado. */
export async function refreshEmulatorLibrary(reconnect = false): Promise<EmulatorScan> {
  await loadRomList().catch((error) => console.warn("ROMs: falha ao ler o roms.json:", error));
  await downloadMissingRoms().catch((error) => console.warn("ROMs: falha no download automático:", error));
  const result = await scanEmulator();
  if (result.found && (reconnect || !emulatorOff())) saveScan(result);
  return result;
}

/**
 * Ao abrir o Client: importa os ROMs da pasta `roms`, sem o jogador pedir, e depois baixa os ROMs do
 * `roms.json` que faltam (o download lê de novo a pasta se baixou algum). Ler primeiro deixa a
 * coleção em cor sem esperar o download. Com o emulador desconectado, só baixa. Pasta sem nenhum ROM
 * não conecta a biblioteca (só atualiza a que já existia).
 */
export async function autoImportEmulator(): Promise<number | null | "off"> {
  if (!isTauri()) return null;
  await loadRomList().catch((error) => console.warn("ROMs: falha ao ler o roms.json:", error));
  if (!emulatorOff()) {
    const current = readEmulatorLibrary();
    const result = await scanEmulator();
    if (result.found && (result.roms.length > 0 || current)) saveScan(result);
  }
  await downloadMissingRoms().catch((error) => console.warn("ROMs: falha no download automático:", error));
  return emulatorOff() ? "off" : readEmulatorLibrary()?.roms.length ?? null;
}

export async function importEmulator(): Promise<EmulatorScan> {
  if (!isTauri()) return { found: false, roms: [] };
  openRomDownload();
  await loadRomList().catch((error) => console.warn("ROMs: falha ao ler o roms.json:", error));
  const download = await downloadWhenFree().catch((error) => { console.warn("ROMs: falha no download:", error); return null; });
  finishRomDownload(download ?? { baixados: [], falhas: [] });
  const result = await scanEmulator();
  if (result.roms.length === 0) throw new Error("Não há ROMs na pasta roms, ao lado do ShmupX. Copie os ROMs (.zip) para ela e tente de novo.");
  saveScan(result);
  return result;
}

export async function openRomsFolder(): Promise<void> {
  if (isTauri()) await invoke("emulador_abrir_pasta_roms");
}

/** Baixa os ROMs que faltam; se o download automático (ao abrir o Client) ainda está em andamento, espera ele terminar e baixa de novo. */
async function downloadWhenFree(): Promise<RomDownload> {
  for (let attempt = 0; attempt < 600; attempt += 1) {
    const result = await downloadMissingRoms();
    if (!result.em_andamento) return result;
    await new Promise((resolve) => setTimeout(resolve, 1500));
  }
  return { baixados: [], falhas: [], em_andamento: true };
}

/** Biblioteca do emulador importada, atualizada em todas as telas quando muda. */
export function useEmulatorLibrary() {
  const [library, setLibrary] = useState<EmulatorLibrary | null>(readEmulatorLibrary);
  useEffect(() => {
    const onChange = (event: Event) => setLibrary((event as CustomEvent<EmulatorLibrary | null>).detail);
    window.addEventListener(EVENT, onChange);
    return () => window.removeEventListener(EVENT, onChange);
  }, []);
  /** Baixa os ROMs que faltam, lê de novo os ROMs (na pasta já conhecida) e guarda o resultado. */
  const refresh = useCallback(() => refreshEmulatorLibrary(true), []);
  const disconnect = useCallback(() => disconnectEmulator(), []);
  const romList = useRomList();
  const owns = useCallback((room: GameRoom) => Boolean(library && romsFor(room).some((rom) => library.roms.includes(rom))), [library, romList]);
  return { library, owns, refresh, disconnect };
}
