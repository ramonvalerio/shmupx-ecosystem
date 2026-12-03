import { useEffect, useState } from "react";
import { useI18n } from "../i18n";
import { useAccountPlaying } from "../data/playing";
import { stopGame, useStoppingGame } from "../data/stopGame";
import { errorMessage } from "../data/errorMessage";
import { coinOnScreen, pressCoin } from "./navigationInput";

/** How long the "pick a game first" hint stays under the button. */
const HINT_MS = 3500;

/**
 * Top-right START GAME / STOP GAME button. START is the same as clicking the coin on screen (the
 * selected game's coin in the Collection or the open room); STOP is the same as the global STOP
 * (data/stopGame) or, with a live on air, ending the live. It turns into STOP while the account is
 * playing anywhere (this PC, MiSTer, phone) or a run is recording here.
 */
export default function GameControlButton({ uid, recording, practiceGames, liveOn, liveEnding, onStopLive }: {
  uid: string;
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

  const active = recording || playing !== null || liveOn;

  function start() {
    setHint(null);
    if (pressCoin()) return;
    // No coin on screen (nothing selected, or another screen): tell the player where to go. A coin
    // that is there but locked (game opening) needs no message.
    if (!coinOnScreen()) setHint(t("Escolha um jogo na coleção para jogar."));
  }

  async function stop() {
    setHint(null);
    try {
      if (liveOn) { await onStopLive(); return; }
      const practicePid = playing?.device === "pc" ? practiceGames[playing.gameId] : undefined;
      await stopGame({ uid, recording, practicePid });
    } catch (failure) {
      setHint(t(errorMessage(failure)));
    }
  }

  const busy = stopping || (liveOn && liveEnding);
  return (
    <div className="game-control">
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
