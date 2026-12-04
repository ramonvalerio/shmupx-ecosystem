import { useRef, type KeyboardEvent, type PointerEvent } from "react";
import { useI18n } from "../i18n";
import { DEFAULT_PANEL_WIDTH, MAX_PANEL_WIDTH, MIN_PANEL_WIDTH, setPanelWidth, usePlayersPanel } from "../data/playersPanel";

/**
 * The left edge of the right-hand panel, the same width on every screen (room players, Collection
 * details, ranking details): drag to resize, double-click for the default, arrows on the keyboard.
 * Goes right before the panel, inside the screen's grid.
 */
export default function PlayersPanelResizer() {
  const { t } = useI18n();
  const { width } = usePlayersPanel();
  const drag = useRef<{ x: number; width: number; scale: number } | null>(null);

  function start(event: PointerEvent<HTMLDivElement>) {
    const panel = event.currentTarget.nextElementSibling as HTMLElement | null;
    if (event.button !== 0 || !panel) return;
    event.preventDefault();
    event.currentTarget.setPointerCapture(event.pointerId);
    // The width on screen may differ from the saved one (narrow window) and the app may be zoomed.
    const scale = panel.offsetWidth ? panel.getBoundingClientRect().width / panel.offsetWidth : 1;
    drag.current = { x: event.clientX, width: panel.offsetWidth, scale };
  }
  function move(event: PointerEvent<HTMLDivElement>) {
    const from = drag.current;
    if (from) setPanelWidth(from.width + (from.x - event.clientX) / from.scale);
  }
  const end = () => { drag.current = null; };
  function key(event: KeyboardEvent<HTMLDivElement>) {
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
    event.preventDefault();
    setPanelWidth(width + (event.key === "ArrowLeft" ? 16 : -16));
  }

  return (
    <div className="players-resizer" role="separator" aria-orientation="vertical" tabIndex={0}
      aria-label={t("Largura do painel lateral")} title={t("Arraste para ajustar a largura")}
      aria-valuenow={width} aria-valuemin={MIN_PANEL_WIDTH} aria-valuemax={MAX_PANEL_WIDTH}
      onPointerDown={start} onPointerMove={move} onPointerUp={end} onPointerCancel={end} onLostPointerCapture={end}
      onDoubleClick={() => setPanelWidth(DEFAULT_PANEL_WIDTH)} onKeyDown={key} />
  );
}
