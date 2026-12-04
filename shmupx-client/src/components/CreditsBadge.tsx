import { useEffect, useState } from "react";
import { useI18n } from "../i18n";
import { useWallet } from "../data/useWallet";
import { useCoinTosses } from "../data/coinSpin";

/** Length of the whole toss (room.css coin-toss, glow and ring). */
const TOSS_MS = 1700;

/**
 * Saldo de fichas (coins): cada partida valendo ranking gasta 1 (PC e MiSTer); o treino não gasta.
 * Sem moldura: a moeda e o número ficam à vista. A moeda tem frente e verso; só quando uma ficha vai
 * ser gasta (data/coinSpin) ela é lançada e gira no ar antes de cair de frente.
 */
export default function CreditsBadge({ uid, className = "", onPlay, playDisabled = false, playTitle, live = false }: {
  uid: string | undefined;
  className?: string;
  /** Com `onPlay`, a ficha é o botão do Play Ranked (insira a ficha para jogar valendo ranking). */
  onPlay?: () => void;
  playDisabled?: boolean;
  playTitle?: string;
  /** Play Ranked com live (só muda o nome do botão para leitores de tela). */
  live?: boolean;
}) {
  const { t } = useI18n();
  const credits = useWallet(uid);
  const turn = useCoinTosses();
  // The spin class goes away once the coin lands: left on, the browser replays the animation every
  // time the screen is shown again. Only a new toss (a credit being spent) spins it.
  const [landed, setLanded] = useState(turn); // a coin that just appeared never spins
  const spinning = turn > landed;
  useEffect(() => {
    if (!spinning) return;
    const timer = window.setTimeout(() => setLanded(turn), TOSS_MS);
    // Hidden before landing: it counts as landed, so coming back does not spin it again.
    return () => { window.clearTimeout(timer); setLanded(turn); };
  }, [turn]);
  // A chave recomeça a animação a cada lançamento.
  const coin = (
    <span key={turn} className={`credits-coin ${spinning ? "is-spinning" : ""}`} aria-hidden="true">
      <span className="credits-coin-3d">
        <img className="credits-coin-face" src="/img/shmupx-token-front.png" alt="" draggable={false} />
        <img className="credits-coin-face is-back" src="/img/shmupx-token-back.png" alt="" draggable={false} />
      </span>
    </span>
  );
  return (
    <div className={`credits-badge ${credits !== null && credits <= 5 ? "is-low" : ""} ${className}`} title={t("Fichas: cada partida valendo ranking gasta 1. O modo treino não gasta.")}>
      {onPlay
        ? <button type="button" className="credits-coin-button" data-tutorial="play-coin" onClick={onPlay} disabled={playDisabled} aria-label={t(live ? "Play Ranked com live" : "Play Ranked")}
            title={playTitle ?? t("Clique na ficha para jogar valendo ranking.")}>{coin}</button>
        : coin}
      <span className="credits-count">
        <strong>{credits ?? "—"}</strong>
        <span className="credits-label">{t(credits === 1 ? "ficha" : "fichas")}</span>
      </span>
    </div>
  );
}
