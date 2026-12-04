import { useMemo } from "react";
import { useGameRanking } from "./useRanking";

export const ONE_CREDIT_EMBLEM = "/img/medals/medal-1cc.png";
export const ONE_CREDIT_LABEL = "1CC: zerou o jogo com 1 crédito";

// The server's maximum page size, so players low on the table still get their emblem.
const LIMIT = 500;

/**
 * Players who cleared the game on one credit: everyone listed in its online 1CC table.
 * An empty `gameId` loads nothing.
 */
export function useOneCreditClears(gameId: string): { players: ReadonlySet<string>; reload: () => void } {
  const ranking = useGameRanking(gameId, "1cc", LIMIT);
  // The hook keeps the previous response while loading: never show one game's clears on another.
  const entries = ranking.data?.jogo_id === gameId ? ranking.data.entradas : undefined;
  const players = useMemo(() => new Set(entries?.map((entry) => entry.jogador_id)), [entries]);
  return { players, reload: ranking.reload };
}
