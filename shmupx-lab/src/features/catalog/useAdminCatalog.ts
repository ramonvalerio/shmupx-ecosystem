import { useCallback, useEffect, useRef, useState } from "react";
import { listGames, type CatalogGame } from "../../lib/backend";
import { errorMessage } from "../../lib/format";

/** Catálogo completo (inclusive rascunhos) lido do backend, só depois do login. */
export function useAdminCatalog(enabled: boolean) {
  const [games, setGames] = useState<CatalogGame[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const requestId = useRef(0);

  const reload = useCallback(async () => {
    const id = ++requestId.current;
    setLoading(true);
    setError(null);
    try {
      const list = await listGames();
      if (id === requestId.current) setGames(list);
    } catch (e) {
      if (id === requestId.current) setError(errorMessage(e));
    } finally {
      if (id === requestId.current) setLoading(false);
    }
  }, []);

  useEffect(() => {
    if (enabled) void reload();
    else {
      requestId.current++;
      setGames([]);
      setLoading(false);
    }
  }, [enabled, reload]);

  /** Aplica na lista o jogo que o backend acabou de confirmar, sem nova ida ao servidor. */
  const upsert = useCallback((saved: CatalogGame) => {
    setGames((current) =>
      [...current.filter((game) => game.id !== saved.id), saved].sort((a, b) => a.id.localeCompare(b.id)),
    );
  }, []);

  /** Tira da lista o jogo que o backend acabou de excluir. */
  const remove = useCallback((id: string) => {
    setGames((current) => current.filter((game) => game.id !== id));
  }, []);

  return { games, loading, error, reload, upsert, remove };
}
