import { useEffect, useRef } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { useRoomPresence } from "../data/useRoomPresence";
import { runningMatch } from "../data/runningMatch";

const SEND_MS = 3000;

/**
 * While this player's ranked match is open: counts who in the room is watching it and sends the number
 * to the ShmupX Emulator, which shows an eye with it at the bottom of the screen.
 */
export default function SpectatorCounter({ roomId, uid }: { roomId: string; uid: string }) {
  const others = useRoomPresence(roomId, uid);
  const count = others.filter((player) => player.watching === uid).length;
  const countRef = useRef(count);
  countRef.current = count;
  const sendRef = useRef<() => void>(() => {});

  useEffect(() => {
    if (!isTauri()) return;
    let cancelled = false;
    // what the match on screen was last told: a new match (insert credit) starts at zero
    let sent = { pid: 0, count: 0 };
    const send = () => void runningMatch().then(async (match) => {
      if (cancelled || !match) return;
      if (sent.pid !== match.pid) sent = { pid: match.pid, count: 0 };
      const next = countRef.current;
      // repeated while someone watches: a command sent while the game is still loading is lost
      if (next === 0 && sent.count === 0) return;
      if (await invoke<boolean>("engine_set_spectators", { pid: match.pid, count: next }).catch(() => false)) sent = { pid: match.pid, count: next };
    });
    sendRef.current = send;
    send();
    const timer = window.setInterval(send, SEND_MS);
    return () => { cancelled = true; window.clearInterval(timer); };
  }, [roomId, uid]);

  // A change in the room reaches the game at once, even with the Client behind it.
  useEffect(() => { sendRef.current(); }, [count]);

  return null;
}
