import { useCallback, useEffect, useMemo, useState } from "react";
import Badge from "../../components/ui/Badge";
import Button from "../../components/ui/Button";
import Switch from "../../components/ui/Switch";
import { Field, Select, TextInput } from "../../components/ui/Field";
import { IconAlert, IconCheck, IconRefresh, IconSearch } from "../../components/ui/Icons";
import {
  getEmailPanel,
  sendEmail,
  setEmailEnabled,
  type AdminUser,
  type EmailAudience,
  type EmailPanel,
  type EmailSendResult,
} from "../../lib/backend";
import { errorMessage, formatDateTime } from "../../lib/format";
import { matchesUser, userName } from "../users/options";

const TEXTAREA =
  "w-full rounded-md border border-white/10 bg-zinc-950 px-3 py-2 text-sm text-zinc-100 outline-none focus:border-cyan-400/60 focus:ring-2 focus:ring-cyan-400/15";
/** Jogadores mostrados de uma vez na escolha; a busca estreita o resto. */
const LISTA_MAXIMA = 60;

const AUDIENCE_LABEL: Record<string, string> = { all: "Todos", users: "Escolhidos", me: "Teste" };

/**
 * Email: liga e desliga o disparo de e-mails (avisos de versão e envio à mão) e manda mensagens
 * para todos os que aceitam avisos, para jogadores escolhidos ou só para você (teste).
 */
export default function EmailView({ users, usersLoading }: { users: AdminUser[]; usersLoading: boolean }) {
  const [panel, setPanel] = useState<EmailPanel | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [toggling, setToggling] = useState(false);
  const [audience, setAudience] = useState<EmailAudience>("me");
  const [selected, setSelected] = useState<string[]>([]);
  const [search, setSearch] = useState("");
  const [subject, setSubject] = useState("");
  const [body, setBody] = useState("");
  const [confirming, setConfirming] = useState(false);
  const [sending, setSending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<EmailSendResult | null>(null);

  const reload = useCallback(async () => {
    try {
      setPanel(await getEmailPanel());
      setLoadError(null);
    } catch (e) {
      setLoadError(errorMessage(e));
    }
  }, []);

  useEffect(() => {
    void reload();
  }, [reload]);

  const withEmail = useMemo(() => users.filter((u) => u.email), [users]);
  const visible = useMemo(() => withEmail.filter((u) => matchesUser(u, search)).slice(0, LISTA_MAXIMA), [withEmail, search]);
  const byUid = useMemo(() => new Map(users.map((u) => [u.uid, u])), [users]);

  const enabled = panel?.enabled ?? false;
  const recipients = audience === "all" ? (panel?.recipients ?? 0) : audience === "users" ? selected.length : 1;
  const tooMany = audience === "all" && recipients > (panel?.max_per_send ?? 0);
  const blocked = audience !== "me" && !enabled;
  const ready = subject.trim() !== "" && body.trim() !== "" && recipients > 0 && !tooMany && !blocked && panel?.configured !== false;

  async function toggle(next: boolean) {
    setToggling(true);
    setError(null);
    try {
      await setEmailEnabled(next);
      await reload();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setToggling(false);
    }
  }

  async function send() {
    setSending(true);
    setError(null);
    setResult(null);
    try {
      setResult(await sendEmail({ audience, uids: audience === "users" ? selected : undefined, subject: subject.trim(), body }));
      setConfirming(false);
      await reload();
    } catch (e) {
      setError(errorMessage(e));
      setConfirming(false);
    } finally {
      setSending(false);
    }
  }

  const toggleUser = (uid: string) => setSelected((current) => (current.includes(uid) ? current.filter((u) => u !== uid) : [...current, uid]));

  const who =
    audience === "all"
      ? `${recipients} jogador(es) que aceitam avisos`
      : audience === "users"
        ? `${recipients} jogador(es) escolhido(s)`
        : "o seu e-mail";

  return (
    <section className="min-w-0 flex-1 overflow-y-auto p-8">
      <div className="mx-auto max-w-4xl space-y-6">
        <header className="flex items-start justify-between gap-4">
          <div>
            <h1 className="text-xl font-semibold text-zinc-100">Email</h1>
            <p className="mt-1 text-sm text-zinc-500">
              Liga e desliga o disparo e manda mensagens aos jogadores. Quem desligou os avisos ou não tem e-mail verificado nunca recebe: aparece como pulado.
            </p>
          </div>
          <Button size="sm" variant="ghost" onClick={() => void reload()}>
            <IconRefresh /> Atualizar
          </Button>
        </header>

        {loadError && (
          <p role="alert" className="flex items-center gap-2 rounded-md border border-red-400/20 bg-red-500/5 p-3 text-xs text-red-200">
            <IconAlert className="flex-shrink-0" /> {loadError}
          </p>
        )}

        <section className="space-y-3 rounded-xl border border-white/5 bg-zinc-900/40 p-5">
          <Switch
            checked={enabled}
            onChange={(next) => void toggle(next)}
            disabled={!panel || toggling}
            label={enabled ? "Disparo de e-mails ligado" : "Disparo de e-mails desligado"}
            description="Vale para os avisos de versão (a fila espera enquanto estiver desligado) e para o envio abaixo. O token do MiSTer e o pedido de troca de nick não dependem disto. O teste para você funciona mesmo desligado."
          />
          <div className="flex flex-wrap items-center gap-2 text-xs text-zinc-500">
            <Badge tone={enabled ? "success" : "warning"}>{enabled ? "Ligado" : "Desligado"}</Badge>
            <Badge tone={panel?.configured === false ? "danger" : "neutral"}>{panel?.configured === false ? "SES não configurado no backend" : "SES configurado"}</Badge>
            <Badge tone="info">{panel ? `${panel.recipients} aceitam avisos` : "…"}</Badge>
            {panel?.updated_at && (
              <span>
                Última mudança: {formatDateTime(panel.updated_at)}
                {panel.updated_by ? ` por ${panel.updated_by}` : ""}
              </span>
            )}
          </div>
        </section>

        <section className="space-y-4 rounded-xl border border-white/5 bg-zinc-900/40 p-5">
          <h2 className="text-sm font-semibold text-zinc-200">Enviar mensagem</h2>
          <Field label="Para quem">
            <Select
              value={audience}
              onChange={(e) => {
                setAudience(e.target.value as EmailAudience);
                setConfirming(false);
              }}
            >
              <option value="me">Só eu (teste)</option>
              <option value="users">Jogadores específicos</option>
              <option value="all">Todos que aceitam avisos{panel ? ` (${panel.recipients})` : ""}</option>
            </Select>
          </Field>

          {audience === "users" && (
            <div className="space-y-2">
              <div className="relative">
                <IconSearch className="pointer-events-none absolute top-1/2 left-3 -translate-y-1/2 text-zinc-500" />
                <TextInput className="pl-9" placeholder="Buscar por nome, @nick ou e-mail" value={search} onChange={(e) => setSearch(e.target.value)} />
              </div>
              <ul className="max-h-56 divide-y divide-white/5 overflow-y-auto rounded-md border border-white/5 bg-zinc-950/60">
                {usersLoading && withEmail.length === 0 && <li className="p-3 text-xs text-zinc-500">Carregando jogadores…</li>}
                {!usersLoading && visible.length === 0 && <li className="p-3 text-xs text-zinc-500">Nenhum jogador com e-mail encontrado.</li>}
                {visible.map((u) => (
                  <li key={u.uid}>
                    <label className="flex cursor-pointer items-center gap-3 px-3 py-2 text-sm hover:bg-white/5">
                      <input type="checkbox" checked={selected.includes(u.uid)} onChange={() => toggleUser(u.uid)} className="accent-cyan-400" />
                      <span className="min-w-0 flex-1 truncate text-zinc-200">{userName(u)}</span>
                      <span className="truncate text-xs text-zinc-500">{u.email}</span>
                    </label>
                  </li>
                ))}
              </ul>
              <p className="text-xs text-zinc-500">
                {selected.length} escolhido(s){visible.length === LISTA_MAXIMA ? ` · mostrando os ${LISTA_MAXIMA} primeiros, use a busca` : ""}.
                {selected.length > 0 && (
                  <button type="button" className="ml-2 text-cyan-300 hover:underline" onClick={() => setSelected([])}>
                    limpar
                  </button>
                )}
              </p>
            </div>
          )}

          <Field label="Assunto">
            <TextInput value={subject} maxLength={150} onChange={(e) => setSubject(e.target.value)} placeholder="Ex.: Manutenção do ranking neste sábado" />
          </Field>
          <Field label="Mensagem" hint="Texto simples. Linha em branco separa parágrafos. O rodapé com o link de descadastro entra sozinho.">
            <textarea className={TEXTAREA} rows={9} value={body} maxLength={20000} onChange={(e) => setBody(e.target.value)} />
          </Field>

          {blocked && (
            <p className="flex items-center gap-2 rounded-md border border-amber-400/20 bg-amber-500/5 p-3 text-xs text-amber-100">
              <IconAlert className="flex-shrink-0 text-amber-300" /> O disparo está desligado: ligue o interruptor acima para enviar a jogadores. O teste para você funciona.
            </p>
          )}
          {tooMany && (
            <p className="flex items-center gap-2 rounded-md border border-amber-400/20 bg-amber-500/5 p-3 text-xs text-amber-100">
              <IconAlert className="flex-shrink-0 text-amber-300" /> Mais de {panel?.max_per_send} destinatários por envio: escolha jogadores específicos.
            </p>
          )}
          {error && (
            <p role="alert" className="flex items-center gap-2 rounded-md border border-red-400/20 bg-red-500/5 p-3 text-xs text-red-200">
              <IconAlert className="flex-shrink-0" /> {error}
            </p>
          )}

          {confirming ? (
            <div className="flex items-center gap-2 rounded-md border border-amber-400/20 bg-amber-500/5 p-3">
              <IconAlert className="flex-shrink-0 text-amber-300" />
              <p className="flex-1 text-xs text-amber-100">
                {audience !== "me" && <strong>Jogadores reais: </strong>}Enviar "{subject.trim()}" para {who}? Não dá para desfazer.
              </p>
              <Button size="sm" variant="info" onClick={() => setConfirming(false)} disabled={sending}>
                Cancelar
              </Button>
              <Button size="sm" variant="primary" loading={sending} onClick={() => void send()}>
                Enviar agora
              </Button>
            </div>
          ) : (
            <Button variant="primary" disabled={!ready} onClick={() => setConfirming(true)}>
              Enviar para {who}
            </Button>
          )}

          {result && (
            <div className="space-y-2 rounded-md border border-white/5 bg-zinc-950/60 p-3 text-xs text-zinc-300">
              <p className="flex items-center gap-2 text-sm font-medium text-zinc-100">
                <IconCheck className="text-emerald-300" /> {result.sent} enviado(s) de {result.requested}
                {result.failed > 0 && <Badge tone="danger">{result.failed} falha(s)</Badge>}
                {result.skipped.length > 0 && <Badge tone="warning">{result.skipped.length} pulado(s)</Badge>}
              </p>
              {result.stopped && <p className="text-red-300">O envio parou por falhas seguidas. {result.error}</p>}
              {!result.stopped && result.error && <p className="text-red-300">Primeiro erro: {result.error}</p>}
              {result.skipped.length > 0 && (
                <ul className="space-y-0.5 text-zinc-400">
                  {result.skipped.map((p) => (
                    <li key={p.uid}>
                      {byUid.get(p.uid) ? userName(byUid.get(p.uid)!) : p.uid}: {p.reason}
                    </li>
                  ))}
                </ul>
              )}
            </div>
          )}
        </section>

        <section className="rounded-xl border border-white/5 bg-zinc-900/40 p-5">
          <h2 className="mb-3 text-sm font-semibold text-zinc-200">Últimos envios</h2>
          {!panel || panel.history.length === 0 ? (
            <p className="text-xs text-zinc-500">{panel ? "Nenhum envio à mão ainda." : "Carregando…"}</p>
          ) : (
            <table className="w-full text-left text-xs">
              <thead className="text-zinc-500">
                <tr>
                  <th className="pb-2 font-medium">Quando</th>
                  <th className="pb-2 font-medium">Assunto</th>
                  <th className="pb-2 font-medium">Para</th>
                  <th className="pb-2 font-medium">Resultado</th>
                  <th className="pb-2 font-medium">Por</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-white/5 text-zinc-300">
                {panel.history.map((h) => (
                  <tr key={h.id}>
                    <td className="py-2 pr-3 whitespace-nowrap text-zinc-500">{h.at ? formatDateTime(h.at) : "—"}</td>
                    <td className="py-2 pr-3">{h.subject}</td>
                    <td className="py-2 pr-3">{AUDIENCE_LABEL[h.audience] ?? h.audience}</td>
                    <td className="py-2 pr-3 whitespace-nowrap">
                      {h.sent}/{h.requested}
                      {h.failed > 0 ? ` · ${h.failed} falha(s)` : ""}
                      {h.skipped > 0 ? ` · ${h.skipped} pulado(s)` : ""}
                    </td>
                    <td className="py-2 text-zinc-500">{h.by}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>
      </div>
    </section>
  );
}
