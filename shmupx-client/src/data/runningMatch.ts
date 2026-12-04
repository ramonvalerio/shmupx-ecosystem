import { useEffect, useState } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";

/** The game open in the ShmupX Emulator on this PC (Rust `engine_running_match`). */
export interface RunningMatch {
  pid: number;
  netplay: boolean;
  /** `false`: the controls come from the MiSTer, not from this PC's mapping. */
  liveControls: boolean;
  /** `false`: a CRT or MiSTer monitor, which only changes on the next game. */
  liveDisplay: boolean;
}

const POLL_MS = 3000;

export async function runningMatch(): Promise<RunningMatch | null> {
  if (!isTauri()) return null;
  return invoke<RunningMatch | null>("engine_running_match").catch(() => null);
}

/** The running game, checked every few seconds while `active`. */
export function useRunningMatch(active: boolean): RunningMatch | null {
  const [match, setMatch] = useState<RunningMatch | null>(null);
  useEffect(() => {
    if (!active) { setMatch(null); return; }
    let cancelled = false;
    const check = () => void runningMatch().then((next) => {
      if (!cancelled) setMatch((old) => (old?.pid === next?.pid ? old : next));
    });
    check();
    const timer = window.setInterval(check, POLL_MS);
    return () => { cancelled = true; window.clearInterval(timer); };
  }, [active]);
  return match;
}
