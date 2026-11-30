import { useCallback, useEffect, useMemo, useState, type FormEvent } from "react";
import Badge from "../../components/ui/Badge";
import Button from "../../components/ui/Button";
import { Field, Select, TextInput } from "../../components/ui/Field";
import { IconAlert, IconRefresh } from "../../components/ui/Icons";
import { deleteRom, listRoms, saveRom, type CatalogGame, type RomEntry } from "../../lib/backend";
import { formatDateTime, errorMessage } from "../../lib/format";

/** BIOS e arquivos que os jogos exigem (`require`). As entradas BIOS já cadastradas entram também. */
const REQUIRE_PADRAO = ["neogeo", "pgm", "snes", "nes"];
/** Sistemas do MAME para jogos de console (`system`). Vazio = arcade. */
const SISTEMAS = ["snes", "nes", "genesis", "megadriv", "megadrij", "pce", "tg16", "sms", "gamegear"];

type Kind = "game" | "bios";
interface Draft { kind: Kind; id: string; download: string; require: string; system: string }
const EMPTY: Draft = { kind: "game", id: "", download: "", require: "", system: "" };

/** Nome do ROM pelo endereço: o nome do `.zip` (`.../sonicwi2.zip` → `sonicwi2`), como o Client lê. */
function romFromUrl(url: string): string | null {
  const file = url.trim().split(/[?#]/)[0].split("/").pop()?.toLowerCase() ?? "";
  const rom = file.endsWith(".zip") ? file.slice(0, -4) : "";
  return /^[a-z0-9_]{1,32}$/.test(rom) ? rom : null;
}

/** A entrada como fica no `roms.json`. */
function asJson(id: string, d: Draft): string {
  const entry: Record<string, unknown> = { download: d.download.trim() };
  if (d.require) entry.require = [d.require];
  if (d.system) entry.system = d.system;
  return `"${id || "id-do-jogo"}": ${JSON.stringify(entry, null, 2)}`;
}

/**
 * Roms: o catálogo de ROMs (`romCatalog/{id}`), o `roms.json` central. O Client baixa ao abrir e
 * passa por cima do `roms.json` que o jogador tem na pasta: um jogo novo ou um endereço trocado aqui
 * chega a todos sem pedir para atualizar arquivo. Cada entrada liga um jogo cadastrado (ou uma BIOS,
 * como `neogeo`) ao `.zip` do ROM, ao que ele exige e, nos consoles, ao sistema do MAME.
 */
export default function RomsView({ games }: { games: CatalogGame[] }) {
  const [roms, setRoms] = useState<RomEntry[]>([]);
  const [loading, setLoading] = useState(false);
  const [listError, setListError] = useState<string | null>(null);
  const [draft, setDraft] = useState<Draft>(EMPTY);
  const [editing, setEditing] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [query, setQuery] = useState("");

  const reload = useCallback(async () => {
    setLoading(true);
    setListError(null);
    try { setRoms(await listRoms()); } catch (e) { setListError(errorMessage(e)); } finally { setLoading(false); }
  }, []);
  useEffect(() => { void reload(); }, [reload]);

  const gameIds = useMemo(() => new Set(games.map((g) => g.id)), [games]);
  const titles = useMemo(() => new Map(games.map((g) => [g.id, g.title])), [games]);
  const titleOf = (id: string) => titles.get(id);
  // Ids que já têm entrada no catálogo.
  const romIds = useMemo(() => new Set(roms.map((r) => r.id)), [roms]);
  // Opções do require: as padrão e as BIOS já cadastradas (entradas que não são jogos).
  const requireOptions = useMemo(() => {
    const bios = roms.filter((r) => !gameIds.has(r.id)).map((r) => r.id);
    return [...new Set([...REQUIRE_PADRAO, ...bios])].sort();
  }, [roms, gameIds]);
  // Jogos ainda sem entrada aparecem primeiro na seleção.
  const gameOptions = useMemo(
    () => [...games].sort((a, b) => Number(romIds.has(a.id)) - Number(romIds.has(b.id)) || a.title.localeCompare(b.title)),
    [games, romIds],
  );

  function edit(rom: RomEntry | null) {
    setEditing(rom?.id ?? null);
    setDraft(rom ? { kind: gameIds.has(rom.id) ? "game" : "bios", id: rom.id, download: rom.download, require: rom.require[0] ?? "", system: rom.system ?? "" } : EMPTY);
    setError(null);
    setNotice(null);
    setConfirmDelete(false);
  }

  const id = (editing ?? draft.id).trim().toLowerCase();
  const rom = romFromUrl(draft.download);

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!id) { setError(draft.kind === "game" ? "Escolha o jogo." : "Informe o id da BIOS (ex.: neogeo)."); return; }
    if (!draft.download.trim().startsWith("https://")) { setError("O download precisa começar com https://."); return; }
    if (!rom) { setError("O download precisa terminar no .zip do ROM (ex.: https://…/sonicwi2.zip)."); return; }
    if (draft.require === id) { setError("A entrada não pode exigir ela mesma."); return; }
    if (!editing && romIds.has(id)) { setError(`Já existe uma entrada para ${id}: abra ela na lista para editar.`); return; }
    setSaving(true);
    setError(null);
    try {
      const saved = await saveRom(id, { download: draft.download.trim(), require: draft.require ? [draft.require] : [], system: draft.system || null });
      setRoms((current) => [...current.filter((r) => r.id !== saved.id), saved].sort((a, b) => a.id.localeCompare(b.id)));
      edit(saved);
      setNotice(`Entrada ${saved.id} salva. Os Clients pegam a mudança na próxima vez que abrirem.`);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setSaving(false);
    }
  }

  async function remove() {
    if (!editing) return;
    if (!confirmDelete) { setConfirmDelete(true); return; }
    setSaving(true);
    try {
      await deleteRom(editing);
      setRoms((current) => current.filter((r) => r.id !== editing));
      edit(null);
      setNotice("Entrada excluída. Os ROMs já baixados continuam nos PCs dos jogadores.");
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setSaving(false);
    }
  }

  const term = query.trim().toLowerCase();
  const visible = term ? roms.filter((r) => r.id.includes(term) || r.rom.includes(term) || (titleOf(r.id) ?? "").toLowerCase().includes(term)) : roms;
  const required = new Set(roms.flatMap((r) => r.require));

  return (
    <section className="flex min-w-0 flex-1 flex-col overflow-hidden">
      <header className="flex flex-wrap items-end justify-between gap-4 px-8 pt-7 pb-5">
        <div>
          <h1 className="text-xl font-semibold text-zinc-100">Roms</h1>
          <p className="mt-1 max-w-2xl text-sm text-zinc-500">
            O <code className="text-zinc-300">roms.json</code> central: de onde cada jogo baixa o ROM. O Client lê esta lista ao abrir e ela passa por cima do arquivo do jogador, então ninguém precisa atualizar o <code className="text-zinc-300">roms.json</code> à mão.
          </p>
        </div>
        <div className="flex items-center gap-2">
          <TextInput value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Buscar jogo ou ROM" className="w-56" aria-label="Buscar" />
          <Button variant="secondary" size="sm" onClick={() => edit(null)}>Nova entrada</Button>
          <Button variant="ghost" onClick={() => void reload()} disabled={loading} title="Recarregar" aria-label="Recarregar"><IconRefresh className={loading ? "animate-spin" : ""} /></Button>
        </div>
      </header>

      <div className="flex min-h-0 flex-1 gap-6 px-8 pb-8">
        <div className="flex min-w-0 flex-1 flex-col">
          {listError && <p role="alert" className="mb-4 flex gap-2 rounded-md border border-red-500/30 bg-red-500/10 px-4 py-3 text-sm text-red-200"><IconAlert className="mt-0.5 flex-shrink-0" />{listError}</p>}
          {notice && <p role="status" className="mb-4 rounded-md border border-emerald-500/30 bg-emerald-500/10 px-4 py-2.5 text-sm text-emerald-200">{notice}</p>}
          <div className="min-h-0 flex-1 overflow-auto rounded-lg border border-white/5">
            {visible.length === 0 ? (
              <div className="flex min-h-56 flex-col items-center justify-center gap-2 px-6 py-14 text-center">
                <p className="text-sm font-medium text-zinc-200">{loading ? "Carregando…" : roms.length === 0 ? "Nenhuma entrada ainda" : "Nada encontrado"}</p>
                {!loading && roms.length === 0 && <p className="max-w-md text-xs text-zinc-500">Enquanto o catálogo estiver vazio, o Client usa a lista que vem no instalador.</p>}
              </div>
            ) : (
              <table className="w-full text-left text-sm">
                <thead className="sticky top-0 bg-zinc-950 text-[11px] tracking-wider text-zinc-500 uppercase">
                  <tr><th className="px-4 py-2.5 font-semibold">Jogo / BIOS</th><th className="px-4 py-2.5 font-semibold">ROM</th><th className="px-4 py-2.5 font-semibold">Require</th><th className="px-4 py-2.5 font-semibold">System</th><th className="px-4 py-2.5 font-semibold">Atualizado</th></tr>
                </thead>
                <tbody>
                  {visible.map((r) => {
                    const title = titleOf(r.id);
                    const missing = r.require.filter((req) => !romIds.has(req));
                    return (
                      <tr key={r.id} onClick={() => edit(r)} aria-selected={editing === r.id}
                        className={`cursor-pointer border-t border-white/5 ${editing === r.id ? "bg-cyan-400/5" : "hover:bg-white/[.03]"}`}>
                        <td className="px-4 py-2.5">
                          <p className="font-medium text-zinc-100">{title ?? r.id}</p>
                          <p className="text-xs text-zinc-500">{title ? r.id : required.has(r.id) ? "BIOS exigida por outros jogos" : "Sem jogo cadastrado com este id"}</p>
                        </td>
                        <td className="px-4 py-2.5 font-mono text-xs text-zinc-300">{r.rom || "—"}</td>
                        <td className="px-4 py-2.5">
                          {r.require.length === 0 ? <span className="text-zinc-600">—</span> : r.require.map((req) => <Badge key={req} tone={missing.includes(req) ? "warning" : "neutral"}>{req}</Badge>)}
                          {missing.length > 0 && <p className="mt-1 text-[11px] text-amber-300">Sem entrada para {missing.join(", ")}</p>}
                        </td>
                        <td className="px-4 py-2.5 text-xs text-zinc-300">{r.system ?? <span className="text-zinc-600">arcade</span>}</td>
                        <td className="px-4 py-2.5 text-xs text-zinc-500">{formatDateTime(r.updated_at ?? undefined)}</td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            )}
          </div>
        </div>

        <form onSubmit={(e) => void submit(e)} aria-label={editing ? "Editar entrada" : "Nova entrada"} className="flex w-[400px] flex-shrink-0 flex-col gap-4 self-start overflow-auto rounded-lg border border-white/5 bg-zinc-950/60 p-5">
          <p className="text-[11px] font-semibold tracking-wider text-zinc-500 uppercase">{editing ? `Editar · ${editing}` : "Nova entrada"}</p>
          {!editing && (
            <Field label="Tipo">
              <Select value={draft.kind} onChange={(e) => setDraft({ ...draft, kind: e.target.value as Kind, id: "" })}>
                <option value="game">Jogo cadastrado</option>
                <option value="bios">BIOS / arquivo exigido (ex.: neogeo, pgm)</option>
              </Select>
            </Field>
          )}
          {!editing && draft.kind === "game" && (
            <Field label="Jogo" hint="O id do jogo é a chave no roms.json.">
              <Select required value={draft.id} onChange={(e) => setDraft({ ...draft, id: e.target.value })}>
                <option value="">Escolha o jogo…</option>
                {gameOptions.map((g) => <option key={g.id} value={g.id}>{g.title} ({g.id}){romIds.has(g.id) ? " · já tem entrada" : ""}</option>)}
              </Select>
            </Field>
          )}
          {!editing && draft.kind === "bios" && (
            <Field label="Id da BIOS" hint="O mesmo nome que os jogos usam no require.">
              <TextInput required value={draft.id} onChange={(e) => setDraft({ ...draft, id: e.target.value.toLowerCase().replace(/[^a-z0-9-]/g, "") })} placeholder="neogeo" list="roms-bios" />
              <datalist id="roms-bios">{requireOptions.map((o) => <option key={o} value={o} />)}</datalist>
            </Field>
          )}
          <Field label="Download" hint={rom ? `ROM: ${draft.system ? `${draft.system}_` : ""}${rom}` : "Endereço https do .zip; o nome do arquivo é o nome do ROM."}>
            <TextInput required value={draft.download} onChange={(e) => setDraft({ ...draft, download: e.target.value })} placeholder="https://fightcade.download/fbneo/arcade/sonicwi2.zip" />
          </Field>
          <div className="grid grid-cols-2 gap-3">
            <Field label="Require" hint="Baixado antes do jogo.">
              <Select value={draft.require} onChange={(e) => setDraft({ ...draft, require: e.target.value })}>
                <option value="">Nenhum</option>
                {requireOptions.filter((o) => o !== id).map((o) => <option key={o} value={o}>{o}</option>)}
              </Select>
            </Field>
            <Field label="System" hint="Só para console.">
              <Select value={draft.system} onChange={(e) => setDraft({ ...draft, system: e.target.value })}>
                <option value="">Nenhum (arcade)</option>
                {SISTEMAS.map((s) => <option key={s} value={s}>{s}</option>)}
              </Select>
            </Field>
          </div>
          {draft.require && !romIds.has(draft.require) && (
            <p className="text-xs text-amber-300">Ainda não há entrada para {draft.require}: cadastre o download dela como BIOS, senão o Client não consegue baixá-la.</p>
          )}
          <div>
            <p className="mb-1.5 text-[11px] font-semibold tracking-wider text-zinc-500 uppercase">No roms.json</p>
            <pre className="overflow-x-auto rounded-md border border-white/5 bg-black/40 p-3 text-xs text-zinc-300">{asJson(id, draft)}</pre>
          </div>
          {error && <p role="alert" className="text-xs text-red-300">{error}</p>}
          <div className="flex gap-2">
            <Button type="submit" variant="success" loading={saving} className="flex-1">Salvar</Button>
            {editing && <Button type="button" variant={confirmDelete ? "danger" : "secondary"} onClick={() => void remove()} disabled={saving}>{confirmDelete ? "Confirmar exclusão" : "Excluir"}</Button>}
          </div>
        </form>
      </div>
    </section>
  );
}
