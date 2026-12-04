import { useSyncExternalStore } from "react";
import { clampPanelWidth, parsePlayersPanel, type PlayersPanel } from "./playersPanelState";

export { DEFAULT_PANEL_WIDTH, MAX_PANEL_WIDTH, MIN_PANEL_WIDTH } from "./playersPanelState";

/** How the player arranged the room's player panel on this PC: its width and the closed sections. */
const KEY = "shmupx.client.playersPanel";

let current: PlayersPanel | null = null;
const listeners = new Set<() => void>();

function snapshot(): PlayersPanel {
  if (!current) {
    let saved: string | null = null;
    try { saved = localStorage.getItem(KEY); } catch { /* defaults */ }
    current = parsePlayersPanel(saved);
  }
  return current;
}

function update(next: PlayersPanel) {
  current = next;
  try { localStorage.setItem(KEY, JSON.stringify(next)); } catch { /* lasts for this session */ }
  listeners.forEach((listener) => listener());
}

const subscribe = (listener: () => void) => { listeners.add(listener); return () => { listeners.delete(listener); }; };

export function usePlayersPanel(): PlayersPanel {
  return useSyncExternalStore(subscribe, snapshot);
}

export function setPanelWidth(width: number) {
  const next = clampPanelWidth(width);
  if (next !== snapshot().width) update({ ...snapshot(), width: next });
}

export function togglePanelSection(id: string) {
  const { closed } = snapshot();
  update({ ...snapshot(), closed: closed.includes(id) ? closed.filter((other) => other !== id) : [...closed, id] });
}
