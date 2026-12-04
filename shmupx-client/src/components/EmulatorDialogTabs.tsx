import { useI18n } from "../i18n";

export type EmulatorDialog = "controls" | "video";

/** The buttons that switch between the controls dialog and the game video dialog, shown in both. */
export default function EmulatorDialogTabs({ current, onSwitch }: { current: EmulatorDialog; onSwitch: (next: EmulatorDialog) => void }) {
  const { t } = useI18n();
  return (
    <div className="ingame-settings-tabs emulator-dialog-tabs" role="tablist">
      <button type="button" role="tab" aria-selected={current === "controls"} onClick={() => onSwitch("controls")}>{t("Controle")}</button>
      <button type="button" role="tab" aria-selected={current === "video"} onClick={() => onSwitch("video")}>{t("Monitor")}</button>
    </div>
  );
}
