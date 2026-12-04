import { useState, useSyncExternalStore } from "react";

/** When the tossed coin lands (room.css coin-toss): enough of the spin to see before the game covers it. */
const COIN_LAND_MS = 1100;

let tosses = 0;
const listeners = new Set<() => void>();

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

/** A credit is about to be spent: the coin on screen (game room, Collection) is tossed. */
export function tossCoin() {
  tosses++;
  listeners.forEach((listener) => listener());
}

/** `tossCoin`, resolving when the coin lands, for a match that opens over the Client. */
export async function spendCoin() {
  tossCoin();
  if (window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) return;
  await new Promise<void>((done) => window.setTimeout(done, COIN_LAND_MS));
}

/** Tosses since this coin came on screen: one that appears later does not replay them. */
export function useCoinTosses(): number {
  const total = useSyncExternalStore(subscribe, () => tosses);
  const [seen] = useState(total);
  return total - seen;
}
