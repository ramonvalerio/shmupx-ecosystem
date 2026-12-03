import { useCallback, useEffect, useState } from "react";
import Badge from "../../components/ui/Badge";
import Button from "../../components/ui/Button";
import Switch from "../../components/ui/Switch";
import { IconAlert, IconRefresh } from "../../components/ui/Icons";
import { getBroadcastConfig, setBroadcastConfig, type BroadcastConfig } from "../../lib/backend";
import { errorMessage, formatDateTime } from "../../lib/format";

const TEXTAREA =
  "w-full rounded-md border border-white/10 bg-zinc-950 px-3 py-2 font-mono text-sm text-zinc-100 outline-none focus:border-cyan-400/60 focus:ring-2 focus:ring-cyan-400/15";

function parseGames(text: string): string[] {
  return [...new Set(text.split(/[\s,]+/).map((g) => g.trim().toLowerCase()).filter(Boolean))];
}

/**
 * Broadcast: the kill switch of the match broadcast (spectator mode) and the ROMs that may be watched.
 * Turning it off ends every live broadcast within seconds.
 */
export default function BroadcastView() {
  const [config, setConfig] = useState<BroadcastConfig | null>(null);
  const [gamesText, setGamesText] = useState("");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const reload = useCallback(async () => {
    try {
      const loaded = await getBroadcastConfig();
      setConfig(loaded);
      setGamesText(loaded.games.join(" "));
      setError(null);
    } catch (e) {
      setError(errorMessage(e));
    }
  }, []);

  useEffect(() => {
    void reload();
  }, [reload]);

  async function save(enabled: boolean, games: string[]) {
    setSaving(true);
    setError(null);
    try {
      const saved = await setBroadcastConfig({ enabled, games });
      setConfig(saved);
      setGamesText(saved.games.join(" "));
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setSaving(false);
    }
  }

  const enabled = config?.enabled ?? false;
  const edited = parseGames(gamesText);
  const changed = config !== null && edited.join(" ") !== config.games.join(" ");

  return (
    <section className="flex-1 overflow-y-auto">
      <div className="mx-auto max-w-3xl space-y-6 p-8">
        <header className="flex items-start justify-between gap-4">
          <div>
            <h1 className="text-xl font-semibold text-zinc-100">Broadcast</h1>
            <p className="mt-1 text-sm text-zinc-500">
              Anyone can watch a ranked match of an allowed game while this is on. Viewers replay the player's inputs, so only games certified
              deterministic (online co-op certification) belong in the list.
            </p>
          </div>
          <Button size="sm" variant="ghost" onClick={() => void reload()}>
            <IconRefresh /> Refresh
          </Button>
        </header>

        {error && (
          <p role="alert" className="flex items-center gap-2 rounded-md border border-red-400/20 bg-red-500/5 p-3 text-xs text-red-200">
            <IconAlert className="flex-shrink-0" /> {error}
          </p>
        )}

        <section className="space-y-3 rounded-xl border border-white/5 bg-zinc-900/40 p-5">
          <Switch
            checked={enabled}
            onChange={(next) => void save(next, config?.games ?? [])}
            disabled={!config || saving}
            label={enabled ? "Match broadcast on" : "Match broadcast off"}
            description="Off: Clients stop offering to watch and every live broadcast ends at its next segment (within about 10 seconds). Players' games are never affected."
          />
          <div className="flex flex-wrap items-center gap-2 text-xs text-zinc-500">
            <Badge tone={enabled ? "success" : "warning"}>{enabled ? "On" : "Off"}</Badge>
            <Badge tone="info">{config ? `${config.games.length} games allowed` : "…"}</Badge>
            {config?.updated_at && (
              <span>
                Last change: {formatDateTime(config.updated_at)}
                {config.updated_by ? ` by ${config.updated_by}` : ""}
              </span>
            )}
          </div>
        </section>

        <section className="space-y-3 rounded-xl border border-white/5 bg-zinc-900/40 p-5">
          <h2 className="text-sm font-semibold text-zinc-200">Allowed games (ROM names)</h2>
          <textarea className={TEXTAREA} rows={4} value={gamesText} onChange={(e) => setGamesText(e.target.value)} disabled={!config || saving} />
          <div className="flex items-center justify-between gap-3">
            <p className="text-xs text-zinc-500">Separated by spaces, commas or lines, as MAME names them (ddonpach, ket, sonicwi2).</p>
            <Button size="sm" onClick={() => void save(enabled, edited)} disabled={!changed || saving}>
              Save list
            </Button>
          </div>
        </section>
      </div>
    </section>
  );
}
