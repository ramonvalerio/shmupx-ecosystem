import { useEffect, useRef, useState } from "react";
import { useI18n } from "../i18n";
import { useAccountPlaying } from "../data/playing";
import { stopGame, useStoppingGame } from "../data/stopGame";
import { errorMessage } from "../data/errorMessage";
import { coinOnScreen, pressCoin, visibleDialog } from "./navigationInput";

/** How long the "pick a game first" hint stays under the button. */
const HINT_MS = 3500;
/** How long START GAME waits for the coin after switching to the game's room, and how often it looks. */
const COIN_WAIT_MS = 2000;
const COIN_POLL_MS = 50;

/**
 * START GAME / STOP GAME button at the top, over the room's players panel, working from any screen. START is the same as clicking
 * the selected game's coin: the one on screen (Collection or the open room) or, from a screen
 * without a coin (Ranking, Events, notifications), the one in that game's room. STOP is the same as the global STOP
 * (data/stopGame) or, with a live on air, ending the live. It turns into STOP while the account is
 * playing anywhere (this PC, MiSTer, phone) or a run is recording here.
 */
export default function GameControlButton({ uid, gameId, onShowGame, recording, practiceGames, liveOn, liveEnding, onStopLive }: {
  uid: string;
  /** Game of the selected tab (open room, or the one selected in the Collection). */
  gameId: string | null;
  /** Brings that game's room, with its coin, to the screen. */
  onShowGame: (gameId: string) => void;
  /** A run is recording on this PC. */
  recording: boolean;
  /** Games open in training on this PC: game id -> pid. */
  practiceGames: Record<string, number>;
  /** A live is on air (or starting): STOP ends it. */
  liveOn: boolean;
  liveEnding: boolean;
  onStopLive: () => Promise<unknown>;
}) {
  const { t } = useI18n();
  const playing = useAccountPlaying();
  const stopping = useStoppingGame();
  const [hint, setHint] = useState<string | null>(null);

  useEffect(() => {
    if (!hint) return;
    const timer = window.setTimeout(() => setHint(null), HINT_MS);
    return () => window.clearTimeout(timer);
  }, [hint]);

  const practicePids = Object.values(practiceGames);
  const active = recording || playing !== null || liveOn || practicePids.length > 0;

  const coinTimer = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearTimeout(coinTimer.current), []);

  function start() {
    setHint(null);
    window.clearTimeout(coinTimer.current);
    // A coin that is there but locked (game opening) needs nothing else.
    if (pressCoin() || coinOnScreen()) return;
    if (!gameId) { setHint(t("Escolha um jogo na coleção para jogar.")); return; }
    onShowGame(gameId);
    pressCoinWhenShown(performance.now() + COIN_WAIT_MS);
  }

  /** The room renders after the screen switch. A dialog on the way (room limit) takes over. */
  function pressCoinWhenShown(deadline: number) {
    coinTimer.current = window.setTimeout(() => {
      if (visibleDialog() || pressCoin() || coinOnScreen()) return;
      if (performance.now() < deadline) pressCoinWhenShown(deadline);
    }, COIN_POLL_MS);
  }

  async function stop() {
    setHint(null);
    try {
      if (liveOn) { await onStopLive(); return; }
      // A training game the account has not registered yet (offline) is still stopped from here.
      const practicePid = playing === null ? practicePids[0] : playing.device === "pc" ? practiceGames[playing.gameId] : undefined;
      await stopGame({ uid, recording, practicePid });
    } catch (failure) {
      setHint(t(errorMessage(failure)));
    }
  }

  const busy = stopping || (liveOn && liveEnding);
  return (
    <div className="game-control">
      <div className="game-control-anchor">
        {active ? (
          <button type="button" className="game-control-button is-stop" disabled={busy} onClick={() => void stop()}
            title={t(liveOn ? "Encerrar a live e o jogo" : "Parar o jogo e liberar a conta")}>
            <GameControlShape />
            <span className="game-control-label">STOP GAME</span>
            <span className="game-control-caption">{busy ? "STOPPING…" : "ABORT // RUN"}</span>
          </button>
        ) : (
          <button type="button" className="game-control-button is-start" onClick={start}
            title={t("Jogar o jogo selecionado: o mesmo que clicar na ficha.")}>
            <GameControlShape />
            <span className="game-control-label">START GAME</span>
            <span className="game-control-caption">READY // RUN</span>
          </button>
        )}
        {hint && <small className="game-control-hint" role="status">{hint}</small>}
      </div>
    </div>
  );
}

/** The chamfered frame of the button: outer edge, inner line and the accent bar on the left. */
function GameControlShape() {
  return (
    <svg className="game-control-shape" viewBox="0 0 200 48" preserveAspectRatio="none" aria-hidden="true">
      <path className="game-control-frame" d="M10 5 H58 L64 1.5 H136 L142 5 H190 L198.5 13 V35 L190 43 H142 L136 46.5 H64 L58 43 H10 L1.5 35 V13 Z" />
      <path className="game-control-inner" d="M12 8.5 H58 L62 6 H138 L142 8.5 H188 L195 15 V33 L188 39.5 H142 L138 42 H62 L58 39.5 H12 L5 33 V15 Z" />
      <path className="game-control-accent" d="M8 14 L11 11.5 H13.5 V36.5 H11 L8 34 Z" />
    </svg>
  );
}
