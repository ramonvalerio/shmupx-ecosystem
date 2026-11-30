import { useCallback, useEffect, useRef, useState } from "react";
import { listReports, type ChatReport } from "../../lib/backend";
import { errorMessage } from "../../lib/format";

const ATUALIZAR_A_CADA_MS = 30_000;

/** Denúncias do chat, lidas do backend enquanto o Users Manager está aberto. */
export function useReports(enabled: boolean) {
  const [reports, setReports] = useState<ChatReport[]>([]);
  const [error, setError] = useState<string | null>(null);
  const requestId = useRef(0);

  const reload = useCallback(async () => {
    const id = ++requestId.current;
    try {
      const list = await listReports();
      if (id !== requestId.current) return;
      setReports(list);
      setError(null);
    } catch (e) {
      if (id === requestId.current) setError(errorMessage(e));
    }
  }, []);

  useEffect(() => {
    if (!enabled) {
      requestId.current++;
      setReports([]);
      return;
    }
    void reload();
    const timer = window.setInterval(() => void reload(), ATUALIZAR_A_CADA_MS);
    return () => window.clearInterval(timer);
  }, [enabled, reload]);

  /** Aplica a denúncia que o backend acabou de confirmar. */
  const replace = useCallback((report: ChatReport) => {
    requestId.current++;
    setReports((current) => current.map((r) => (r.id === report.id ? report : r)));
  }, []);

  return { reports, error, reload, replace };
}
