import { useEffect, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useI18n } from "../i18n";
import { followShownDisplay, useEmulatorSettings } from "../data/emulatorSettings";
import { runningMatch, type RunningMatch } from "../data/runningMatch";
import CabinetControlMapper from "./CabinetControlMapper";
import GameVideoPanel from "./GameVideoPanel";
import { useDialogFocus } from "./useDialogFocus";
import DialogClose from "./DialogClose";

const OPEN_EVENT = "shmupx:ingame-settings";

/** The room button: the same dialog as F1 in the game. */
export function openInGameSettings() {
  window.dispatchEvent(new CustomEvent(OPEN_EVENT));
}

/**
 * Controls and monitor with a game open: F1 in the ShmupX Emulator (or the button in the room) brings
 * the Client forward with this dialog. Changes apply to the running game at once.
 */
export default function InGameSettings() {
  const [open, setOpen] = useState(false);
  useEffect(() => {
    const show = () => setOpen(true);
    window.addEventListener(OPEN_EVENT, show);
    const stop = isTauri() ? listen<{ kind: string; text: string | null }>("engine://overlay", ({ payload }) => {
      if (payload.kind === "open_settings") show();
      if (payload.kind === "display" && payload.text) followShownDisplay(payload.text).catch((error) => console.warn("display: could not follow the shown screen:", error));
    }) : null;
    return () => {
      window.removeEventListener(OPEN_EVENT, show);
      void stop?.then((unlisten) => unlisten());
    };
  }, []);
  return open ? <InGameSettingsDialog onClose={() => setOpen(false)} /> : null;
}

function InGameSettingsDialog({ onClose }: { onClose: () => void }) {
  const { t } = useI18n();
  const ref = useDialogFocus(true, onClose);
  const [tab, setTab] = useState<"controls" | "monitor">("controls");
  const [match, setMatch] = useState<RunningMatch | null>(null);
  const { settings, update, saved } = useEmulatorSettings();
  useEffect(() => { void runningMatch().then(setMatch); }, []);
  const note = tab === "controls"
    ? match && !match.liveControls ? t("Neste jogo o controle é o ligado no MiSTer. O que mudar aqui vale nos jogos com o controle deste PC.") : t("O que mudar aqui já vale no jogo aberto.")
    : match && !match.liveDisplay ? t("Neste jogo o monitor é o de tubo ou o do MiSTer. O que mudar aqui vale a partir do próximo jogo.") : t("O monitor e a tela cheia mudam na hora. A resolução e o monitor do MiSTer valem a partir do próximo jogo.");
  return (
    <div className="controller-dialog-backdrop" onMouseDown={(event) => { if (event.target === event.currentTarget) onClose(); }}>
      <div ref={ref} role="dialog" aria-modal="true" aria-labelledby="ingame-settings-title" tabIndex={-1} className="controller-dialog ingame-settings-dialog">
        <header>
          <div>
            <h2 id="ingame-settings-title">{t("Controle e monitor")}</h2>
            <p>{t("Para voltar ao jogo, feche esta janela e clique na tela do jogo. No Ranked, o jogo continua rodando enquanto você ajusta.")}</p>
          </div>
          <DialogClose onClick={onClose} />
        </header>
        <div className="controller-dialog-body">
          <div className="ingame-settings-tabs" role="tablist">
            <button type="button" role="tab" aria-selected={tab === "controls"} onClick={() => setTab("controls")}>{t("Controle")}</button>
            <button type="button" role="tab" aria-selected={tab === "monitor"} onClick={() => setTab("monitor")}>{t("Monitor")}</button>
          </div>
          <p className="muted ingame-settings-note">{note}</p>
          {tab === "controls" ? <CabinetControlMapper /> : <>
            <GameVideoPanel settings={settings} update={update} />
            {!saved && <p className="muted">{t("Não foi possível salvar neste dispositivo.")}</p>}
          </>}
        </div>
      </div>
    </div>
  );
}
