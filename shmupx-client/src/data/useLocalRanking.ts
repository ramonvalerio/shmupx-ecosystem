import { useEffect, useState } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

/** Uma run válida guardada neste PC (Rust `capture::ranking_local`). */
export interface LocalRankingEntry {
  run_id: string;
  jogo_id: string;
  score: number;
  vidas_perdidas: number;
  continues: number;
  zerou: boolean;
  /** Rota percorrida (letras maiúsculas seguidas) e bombas usadas, nos jogos em que o motor lê. */
  rota?: string | null;
  bombas?: number | null;
  nave?: string | null;
  sobrevivencia_ms?: number | null;
  estagio?: number | null;
  /** Loop of the run, for games with loops. Not recorded yet. */
  loop?: number | null;
  modo: string | null;
  /** "steam" or "emulator"; unknown for runs of older Clients. */
  platform?: string | null;
  /** Quando a partida terminou (ms). */
  quando: number;
  /** Ficou no ranking online (era o recorde do jogador quando foi enviada). */
  online: boolean;
  /** Ainda não chegou ao servidor (jogada offline ou envio com falha): vai quando ele responder. */
  pendente?: boolean;
  /** Jogada com o servidor fora do ar (a ficha é cobrada quando sincroniza). */
  offline?: boolean;
  /** Último motivo de recusa do servidor ao sincronizar (ex.: sem fichas). */
  erro_sincronizacao?: string | null;
}

/**
 * Ranking local do jogo: todas as runs válidas da conta neste PC, do maior placar para o menor. O
 * ranking online guarda só o recorde; o histórico fica aqui (e não entra em nenhuma comparação).
 */
export function useLocalRanking(uid: string | undefined, gameId: string, active: boolean): LocalRankingEntry[] {
  const [entries, setEntries] = useState<LocalRankingEntry[]>([]);
  useEffect(() => {
    if (!active || !isTauri()) { setEntries([]); return; }
    setEntries([]);
    let alive = true;
    const load = () => invoke<LocalRankingEntry[]>("ranking_local", { uid: uid ?? null, jogoId: gameId })
      .then((list) => { if (alive) setEntries(list); })
      .catch(() => { if (alive) setEntries([]); });
    void load();
    const stop = listen<string>("ranking-local://mudou", (event) => { if (event.payload === gameId) void load(); });
    return () => { alive = false; void stop.then((unlisten) => unlisten()); };
  }, [uid, gameId, active]);
  return entries;
}

/**
 * Runs of this game's room whose replay is on this PC. `null` while unknown, or when the installed
 * program cannot play replays (the interface can be newer than it).
 */
export function useLocalReplays(gameId: string, active: boolean): Set<string> | null {
  const [runs, setRuns] = useState<Set<string> | null>(null);
  useEffect(() => {
    if (!active || !isTauri()) return;
    let alive = true;
    const load = () => invoke<string[]>("replay_list")
      .then((list) => { if (alive) setRuns(new Set(list)); })
      .catch(() => { if (alive) setRuns(null); });
    void load();
    const stop = listen<string>("ranking-local://mudou", (event) => { if (event.payload === gameId) void load(); });
    return () => { alive = false; void stop.then((unlisten) => unlisten()); };
  }, [gameId, active]);
  return runs;
}
