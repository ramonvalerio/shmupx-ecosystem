import { useCallback, useEffect, useState } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { useI18n } from "../i18n";
import { RECORD_GAMEPLAY_SOON, setRecordGameplay, useRecordGameplay } from "../data/recordGameplay";

interface Destino {
  gravar: boolean;
  pasta: string;
  disco_livre: number | null;
  disco_total: number | null;
  gravacoes: number;
  gravacoes_bytes: number;
}

/** Bytes em GB/MB legível (1 casa). */
function size(bytes: number | null, locale: string): string {
  if (bytes === null) return "—";
  const gb = bytes / 1024 ** 3;
  return gb >= 1
    ? `${gb.toLocaleString(locale, { maximumFractionDigits: 1 })} GB`
    : `${(bytes / 1024 ** 2).toLocaleString(locale, { maximumFractionDigits: 1 })} MB`;
}

/**
 * Configurações › Armazenamento: "Gravar gameplays" (desmarcado por padrão) e a pasta dos vídeos
 * (`recordings`, ao lado do ShmupX), com o espaço livre do disco e o quanto os vídeos do ShmupX já
 * ocupam nela.
 */
/** `onShowRuns`: link para a tela de Submissões (fora de uso por enquanto: sem ele, o link some). */
export default function StorageSettings({ onShowRuns }: { onShowRuns?: () => void }) {
  const { t, locale } = useI18n();
  const [destino, setDestino] = useState<Destino | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    if (!isTauri()) return;
    try { setDestino(await invoke<Destino>("gravacoes_destino")); setError(null); }
    catch (failure) { setError(String(failure)); }
  }, []);
  useEffect(() => { void load(); }, [load]);

  // A sala muda a mesma opção: acompanha o que ela gravar.
  const recordGameplay = useRecordGameplay();
  useEffect(() => {
    if (recordGameplay !== null) setDestino((atual) => (atual && atual.gravar !== recordGameplay ? { ...atual, gravar: recordGameplay } : atual));
  }, [recordGameplay]);

  async function setRecording(gravar: boolean) {
    setBusy(true);
    setError(null);
    try { setDestino(await setRecordGameplay<Destino>(gravar)); }
    catch (failure) { setError(String(failure)); }
    finally { setBusy(false); }
  }

  const used = destino && destino.disco_total !== null && destino.disco_livre !== null ? 1 - destino.disco_livre / destino.disco_total : null;
  const lowSpace = destino?.disco_livre !== null && destino?.disco_livre !== undefined && destino.disco_livre < 5 * 1024 ** 3;

  return <div className="storage-settings">
    <label className="storage-record">
      <input type="checkbox" checked={!RECORD_GAMEPLAY_SOON && (destino?.gravar ?? false)} disabled={RECORD_GAMEPLAY_SOON || busy || !destino} onChange={(event) => void setRecording(event.target.checked)} />
      <span><span className="storage-record-title">{t("Gravar gameplays")}{RECORD_GAMEPLAY_SOON && <i className="coming-soon-tag">{t("Em breve")}</i>}</span><small>{t("Grava em vídeo cada partida, no Ranked e no Treino, com o som do jogo. A live não grava aqui: ela fica no seu canal do YouTube.")}</small></span>
    </label>
    {destino && !destino.gravar && <p className="muted">{t("Desmarcado, nada fica gravado. Jogos validados pelo vídeo gravam só para a validação, e o vídeo é apagado em seguida.")}</p>}
    <div className="storage-folder">
      <code title={destino?.pasta}>{destino?.pasta ?? t("Carregando…")}</code>
    </div>
    <div className="storage-actions">
      <button type="button" className="secondary-action" disabled={!destino} onClick={() => void invoke("gravacoes_abrir_pasta").catch((failure) => setError(String(failure)))}>{t("Abrir pasta")}</button>
    </div>

    {destino && <dl className="storage-facts">
      <div><dt>{t("Espaço livre no disco")}</dt><dd className={lowSpace ? "is-low" : ""}>{size(destino.disco_livre, locale)}{destino.disco_total !== null && <small> {t("de {total}", { total: size(destino.disco_total, locale) })}</small>}</dd></div>
      <div><dt>{t("Ocupado pelas gravações do ShmupX")}</dt><dd>{size(destino.gravacoes_bytes, locale)} <small>{t("({count} vídeos)", { count: destino.gravacoes })}</small></dd></div>
    </dl>}
    {used !== null && (
      <div className="storage-bar" role="img" aria-label={t("Disco {percent}% ocupado", { percent: Math.round(used * 100) })}>
        <span style={{ width: `${Math.min(100, used * 100)}%` }} />
        {destino && destino.disco_total ? <span className="storage-bar-runs" style={{ width: `${Math.min(100, (destino.gravacoes_bytes / destino.disco_total) * 100)}%` }} /> : null}
      </div>
    )}
    {lowSpace && <p className="mode-error-inline">{t("Pouco espaço livre: uma run longa pode não caber. Libere espaço no disco.")}</p>}
    {error && <p className="mode-error-inline" role="alert">{t(error)}</p>}
    {onShowRuns && <button type="button" className="text-action" onClick={onShowRuns}>{t("Ver runs desta sessão →")}</button>}
  </div>;
}
