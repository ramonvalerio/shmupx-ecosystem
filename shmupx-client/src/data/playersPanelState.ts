/** The saved arrangement of the room's player panel: limits and parsing, without React. */
export const DEFAULT_PANEL_WIDTH = 336;
export const MIN_PANEL_WIDTH = 260;
export const MAX_PANEL_WIDTH = 560;

export interface PlayersPanel { width: number; closed: string[] }

export const clampPanelWidth = (width: number) => Math.round(Math.min(MAX_PANEL_WIDTH, Math.max(MIN_PANEL_WIDTH, width)));

export function parsePlayersPanel(saved: string | null): PlayersPanel {
  try {
    const value = JSON.parse(saved ?? "null") as { width?: unknown; closed?: unknown } | null;
    return {
      width: typeof value?.width === "number" && Number.isFinite(value.width) ? clampPanelWidth(value.width) : DEFAULT_PANEL_WIDTH,
      closed: Array.isArray(value?.closed) ? value.closed.filter((id): id is string => typeof id === "string") : [],
    };
  } catch { return { width: DEFAULT_PANEL_WIDTH, closed: [] }; }
}
