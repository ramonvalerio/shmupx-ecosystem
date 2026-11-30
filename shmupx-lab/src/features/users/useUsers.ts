import { useCallback, useEffect, useRef, useState } from "react";
import { listUsers, type AdminUser, type UserModeration } from "../../lib/backend";
import { errorMessage } from "../../lib/format";

/** A situação (online, ausente…) muda a cada 30 s no Client; a lista acompanha. */
const ATUALIZAR_A_CADA_MS = 20_000;

/** Jogadores cadastrados, lidos do backend enquanto o Users Manager ou o Coins Manager estão abertos. */
export function useUsers(enabled: boolean) {
  const [users, setUsers] = useState<AdminUser[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [updatedAt, setUpdatedAt] = useState<Date | null>(null);
  const requestId = useRef(0);

  const reload = useCallback(async (quiet = false) => {
    const id = ++requestId.current;
    if (!quiet) setLoading(true);
    try {
      const list = await listUsers();
      if (id !== requestId.current) return;
      setUsers(list);
      setUpdatedAt(new Date());
      setError(null);
    } catch (e) {
      if (id === requestId.current) setError(errorMessage(e));
    } finally {
      if (!quiet) setLoading(false);
    }
  }, []);

  useEffect(() => {
    if (!enabled) {
      requestId.current++;
      setUsers([]);
      setUpdatedAt(null);
      return;
    }
    void reload();
    const timer = window.setInterval(() => void reload(true), ATUALIZAR_A_CADA_MS);
    return () => window.clearInterval(timer);
  }, [enabled, reload]);

  /** Aplica na lista a moderação que o backend acabou de confirmar. */
  const setModeration = useCallback((uid: string, moderation: UserModeration) => {
    requestId.current++;
    setUsers((current) => current.map((user) => (user.uid === uid ? { ...user, moderation } : user)));
  }, []);

  return { users, loading, error, updatedAt, reload, setModeration };
}
