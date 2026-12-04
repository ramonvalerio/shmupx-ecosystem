import { useEffect, useId, useRef, useState, useSyncExternalStore, type ReactNode } from "react";
import { useI18n } from "../i18n";
import type { GameMode, GameRoom, PlayOn } from "../types/room";
import { liveActive, liveTakesGame, useLive, useYouTube, type LiveLaunch } from "../data/useLive";
import { romsFor, systemFor } from "../data/emulatorLibrary";
import { emulatorVideoForLaunch, readEmulatorSettings } from "../data/emulatorSettings";
import { readMisterLibrary } from "../data/misterLibrary";
import { checkMister } from "../data/launchFailure";
import MisterConnectDialog from "./MisterConnectDialog";
import { caravanSecondsOf, runModeOf, setLastRankedMode } from "../data/gameModes";
import { rankedLaunchFields } from "../data/playerCard";
import { tossCoin } from "../data/coinSpin";
import { readEmulatorControls } from "../data/emulatorControls";
import { isSupported } from "../data/validation";
import CreditsBadge from "./CreditsBadge";
import { useDialogFocus } from "./useDialogFocus";
import { useWallet } from "../data/useWallet";
import { RANKED_MISTER_OFF, type useGameLauncher } from "./useGameLauncher";
import { eventRunning, playableEvents, useEvents, type ClientEvent } from "../data/events";
import { RECORD_GAMEPLAY_SOON, setRecordGameplay, useRecordGameplay } from "../data/recordGameplay";
import ToggleSwitch from "./ToggleSwitch";
import { errorMessage } from "../data/errorMessage";
import { DIFFICULTIES, HARD_RELEASED, difficultyBlock, difficultyHint, setDifficulty, useDifficulty } from "../data/difficulty";
import { useOneCreditClears } from "../data/oneCreditClears";

// The "YouTube live" and "Record gameplay" switches are hidden for now. While hidden, a saved live
// preference is ignored, so a match never goes on air without a visible control.
const SHOW_LIVE_AND_RECORD_OPTIONS: boolean = false;

/** Opções do Play Ranked: transmitir no YouTube e se a live é pública. */
export interface LivePrefs { on: boolean; public: boolean }

// Lembradas entre as salas e a Coleção (as duas telas mostram e mudam as mesmas opções).
const KEY = "shmupx.client.livePrefs.v1";
const listeners = new Set<() => void>();
let cache: { raw: string | null; value: LivePrefs } | null = null;
function readLivePrefs(): LivePrefs {
  let raw: string | null = null;
  try { raw = localStorage.getItem(KEY); } catch { /* sem armazenamento: padrões */ }
  if (cache && cache.raw === raw) return cache.value;
  let value: LivePrefs = { on: false, public: false };
  try {
    const saved = JSON.parse(raw ?? "{}") as Partial<LivePrefs>;
    // "Quem pode assistir" saiu por enquanto: a live é sempre só com link (não listada).
    value = { on: SHOW_LIVE_AND_RECORD_OPTIONS && saved.on === true, public: false };
  } catch { /* valor inválido: padrões */ }
  cache = { raw, value };
  return value;
}
export function setLivePrefs(next: Partial<LivePrefs>) {
  try { localStorage.setItem(KEY, JSON.stringify({ ...readLivePrefs(), ...next })); } catch { /* fica só nesta sessão */ }
  listeners.forEach((listener) => listener());
}
export function useLivePrefs(): LivePrefs {
  return useSyncExternalStore((listener) => { listeners.add(listener); return () => listeners.delete(listener); }, readLivePrefs);
}

/**
 * Live do jogo (só no Play Ranked): começar e encerrar. A live entra no ar primeiro, com a tela de
 * espera da ShmupX; só depois o Rust abre o jogo no modo ranked (estado inicial de 1 crédito, sem
 * continue) e a run começa como num Play Ranked comum (ficha e gravação).
 */
export function useRankedLive(room: GameRoom) {
  const live = useLive();
  const prefs = useLivePrefs();
  const [liveError, setLiveError] = useState<string | null>(null);
  const liveHere = live.state.game_id === room.id;
  const liveOn = liveActive(live.state);

  /** Play Ranked com live: confere o jogo instalado e põe a live no ar; o jogo abre depois dela. */
  async function start(platform: PlayOn, ensureInstalled: (platform: PlayOn) => Promise<boolean>, mode?: GameMode) {
    setLiveError(null);
    if (platform === "mister") return;
    try {
      if (!(await ensureInstalled(platform))) return;
      // No wait: the live takes a while to go on air, with the Client still on screen.
      tossCoin();
      const launch: LiveLaunch = platform === "steam"
        ? { platform: "steam", steamAppId: room.steamAppId, semSteam: room.noSteamProtection === true }
        : { platform: "emulator", roms: romsFor(room), sistema: systemFor(room), motorVideo: emulatorVideoForLaunch(), motorControles: readEmulatorControls(),
          ...(await rankedLaunchFields(caravanSecondsOf(room), mode === "caravan", true)) };
      // O servidor monta o título com o jogador (`Ketsui · HI-SCORE — jogador | ShmupX`); este é o
      // de reserva, para um servidor antigo.
      const runMode = runModeOf(mode ?? "highscore");
      setLastRankedMode(room.id, mode === "caravan" ? "caravan" : "highscore");
      await live.start(room.id, `${room.title} · ${runMode.startsWith("caravan") ? "CARAVAN" : "HI-SCORE"} | ShmupX`, prefs.public, launch, runMode);
    } catch (error) {
      setLiveError(errorMessage(error));
    }
  }

  async function stop() {
    setLiveError(null);
    try {
      await live.stop();
    } catch (error) {
      setLiveError(errorMessage(error));
    }
  }

  return { live, prefs, liveError, setLiveError, liveHere, liveOn, start, stop };
}

/** Depois de inserir a ficha: Training Mode (grátis, sem ranking) ou Ranked Mode (1 ficha). */
const MODE_LABEL: Record<GameMode, string> = { highscore: "Hi-Score", "1cc": "1CC", caravan: "Caravan" };
const PLATFORM_LABEL: Record<PlayOn, string> = { steam: "Steam", emulator: "Emulador", mister: "MiSTer" };

/** Event Mode: um evento em que o jogador se inscreveu e que vale neste jogo, e por que não dá para jogar agora. */
interface EventChoice { event: ClientEvent; blocked: string | null }

function PlayModeDialog({ game, mode, platform, withLive, livePublic, rankedBlocked, rankingSoon, events, onTraining, onRanked, onEvent, onClose }: {
  game: string; mode: GameMode; platform: PlayOn | null; withLive: boolean; livePublic: boolean; rankedBlocked: string | null;
  /** O jogo ainda não tem ranking (sem script de validação): o cartão do Ranked Mode leva o sticker. */
  rankingSoon: boolean;
  events: EventChoice[];
  onTraining: () => void; onRanked: () => void; onEvent: (event: ClientEvent) => void; onClose: () => void;
}) {
  const { t } = useI18n();
  // O que está marcado no painel: modo de jogo, plataforma e a live (com quem pode assistir).
  const rankedSetup = [
    { key: "mode", label: t(MODE_LABEL[mode]) },
    ...(platform ? [{ key: "platform", label: t(PLATFORM_LABEL[platform]) }] : []),
    ...(withLive ? [{ key: "live", label: `${t("Live")} · ${t(livePublic ? "Pública" : "Só com link")}`, live: true }] : []),
  ];
  const ref = useDialogFocus(true, onClose);
  // Atalhos: 1 = Training Mode, 2 = Ranked Mode, 3 em diante = os eventos (Esc fecha pelo useDialogFocus).
  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      if (event.repeat || event.ctrlKey || event.metaKey || event.altKey) return;
      const choice = events[Number(event.key) - 3];
      if (event.key === "1") { event.preventDefault(); onTraining(); }
      else if (event.key === "2" && !rankedBlocked) { event.preventDefault(); onRanked(); }
      else if (choice && !choice.blocked) { event.preventDefault(); onEvent(choice.event); }
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onTraining, onRanked, onEvent, rankedBlocked, events]);
  return (
    <div className="controller-dialog-backdrop" onMouseDown={(event) => { if (event.target === event.currentTarget) onClose(); }}>
      <div ref={ref} role="dialog" aria-modal="true" aria-labelledby="play-mode-title" tabIndex={-1} className="controller-dialog play-mode-dialog">
        <header>
          <div>
            <h2 id="play-mode-title">{game}</h2>
            <p>{t("Como você quer jogar?")}</p>
          </div>
        </header>
        <div className="play-mode-choices" data-tutorial="play-mode-choices">
          <button type="button" className="play-mode-choice is-training" onClick={onTraining} aria-keyshortcuts="1">
            <span className="play-mode-art" aria-hidden="true" />
            <span className="play-mode-text">
              <strong>{t("Training Mode")}</strong>
              <small>{t("Não gasta ficha, não vale para o ranking e não transmite live.")}</small>
            </span>
          </button>
          <button type="button" className="play-mode-choice is-ranked" onClick={onRanked} disabled={Boolean(rankedBlocked)} title={rankedBlocked ?? undefined} aria-keyshortcuts="2">
            <span className="play-mode-art" aria-hidden="true">
              <img className="play-mode-coin" src="/img/shmupx-token-front.png" alt="" draggable={false} />
            </span>
            {rankingSoon && <span className="coming-soon-sticker">{t("Ranking em breve")}</span>}
            <span className="play-mode-text">
              <strong>{t("Ranked Mode")}</strong>
              {rankedBlocked ? <small>{rankedBlocked}</small> : <>
                <span className="play-mode-setup">
                  {rankedSetup.map((item) => <span key={item.key} className={item.live ? "is-live" : undefined}>{item.label}</span>)}
                </span>
                <small>{t("Gasta 1 ficha e vale para o ranking.")}</small>
              </>}
            </span>
          </button>
          {events.map(({ event, blocked }, i) => (
            <button key={event.id} type="button" className="play-mode-choice is-event" onClick={() => onEvent(event)} disabled={Boolean(blocked)} title={blocked ?? undefined} aria-keyshortcuts={i + 3 <= 9 ? String(i + 3) : undefined}>
              <span className="play-mode-art" aria-hidden="true" style={event.banner_url ? { backgroundImage: `url("${event.banner_url}")` } : undefined}>
                {!event.banner_url && <img className="play-mode-coin" src="/img/shmupx-token-front.png" alt="" draggable={false} />}
              </span>
              <span className="play-mode-text">
                <strong>{t("Event Mode")} · {event.title}</strong>
                {blocked ? <small>{blocked}</small> : <>
                  <span className="play-mode-setup">
                    <span>{t(MODE_LABEL[event.mode] ?? event.mode)}</span>
                    {platform && <span>{t(PLATFORM_LABEL[platform])}</span>}
                    {withLive && <span className="is-live">{t("Live")}</span>}
                  </span>
                  <small>{t("Gasta 1 ficha e vale para o evento e o ranking.")}</small>
                </>}
              </span>
            </button>
          ))}
        </div>
        <footer><span className="play-mode-hint">{events.length > 0 ? t("Aperte de 1 a {last} para escolher", { last: Math.min(9, events.length + 2) }) : t("Aperte 1 ou 2 para escolher")}</span><button type="button" className="secondary-action" onClick={onClose}>{t("Cancelar")}</button></footer>
      </div>
    </div>
  );
}

/**
 * Play: a ficha (clique nela: ela gira e pergunta Training Mode ou Ranked Mode) com o saldo e as
 * opções da partida (modo de jogo e plataforma em `setup`, e a live no YouTube). Na sala, as opções
 * ficam empilhadas à esquerda e a ficha com o saldo alinhada à direita; no painel da Coleção
 * (`compact`), tudo numa coluna, com a ficha em cima.
 */
export default function RankedPanel({ room, uid, launcher, mode, platform, ranked, busy, compact = false, setup }: {
  room: GameRoom;
  uid: string | undefined;
  launcher: ReturnType<typeof useGameLauncher>;
  mode: GameMode;
  platform: PlayOn | null;
  ranked: ReturnType<typeof useRankedLive>;
  /** Modo de jogo e plataforma: na sala, em cima da live; na Coleção, logo abaixo da ficha. */
  setup?: ReactNode;
  /** Jogo aberto ou parando: sem Play Ranked e com as opções presas. */
  busy: boolean;
  compact?: boolean;
}) {
  const { t } = useI18n();
  const uidLabel = useId();
  const youtube = useYouTube();
  // A cada Play Ranked, a moeda das fichas é lançada e gira.
  const [coinSpin, setCoinSpin] = useState(0);
  const { live, prefs, liveHere, liveOn } = ranked;
  const comingSoon = !isSupported(room);
  // Live indisponível: no MiSTer (a live transmite a janela do jogo neste PC) ou sem canal conectado.
  // Plataforma da partida: a marcada no painel; sem nenhuma marcada (jogo ainda não importado),
  // a primeira em que ele roda — abre direto, e o aviso de jogo não encontrado explica se faltar.
  const target = platform ?? launcher.platforms[0] ?? null;
  const liveUnavailable = target === "mister"
    ? t("No MiSTer não dá para transmitir: a live mostra a janela do jogo neste computador.")
    : !youtube.connection?.connected ? t("Para transmitir, conecte seu canal do YouTube em Configurações › Integrações.") : null;
  // Live no ar com um jogo do ShmupX Emulator: o Play Ranked deste jogo (no emulador) troca o jogo
  // na mesma janela e a run entra na mesma live.
  const liveSwitch = liveOn && liveTakesGame(live.state, target);
  const withLive = (prefs.on && !liveUnavailable) || liveSwitch;
  const liveLabel = live.state.status === "preparing" ? t("Criando a live…")
    : live.state.status === "connecting" ? t("Conectando ao YouTube…")
    : live.state.status === "live" && !live.state.game_open ? t("Abrindo o jogo…")
    : live.state.status === "ending" ? t("Encerrando…")
    : t("End live");
  const optionsLocked = comingSoon || busy || liveOn;
  // Live deste jogo no ar (ou abrindo): as opções mostram como ela está.
  const liveHereOn = liveOn && liveHere;

  const credits = useWallet(uid);
  // Clique na ficha: ela gira e, quase no fim do giro, pergunta Training Mode ou Ranked Mode.
  const [choosing, setChoosing] = useState(false);
  // Vídeo na TV do MiSTer com o MiSTer fora do ar: antes dos modos, a janela Conectar MiSTer FPGA.
  const [connectingMister, setConnectingMister] = useState(false);
  const chooseTimer = useRef<number | undefined>(undefined);
  const coinClick = useRef(0);
  useEffect(() => () => { window.clearTimeout(chooseTimer.current); coinClick.current++; }, []);
  async function insertCoin() {
    setCoinSpin((n) => n + 1);
    window.clearTimeout(chooseTimer.current);
    const click = ++coinClick.current;
    const reduced = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    // A conferência do MiSTer (até 1,5 s) corre junto com o giro da ficha.
    const spun = new Promise<void>((done) => { chooseTimer.current = window.setTimeout(done, reduced ? 0 : 1100); });
    const [misterOk] = await Promise.all([misterTvReady(), spun]);
    // Outro clique na ficha (ou a tela fechou) enquanto conferia: vale o último.
    if (click !== coinClick.current) return;
    if (misterOk) setChoosing(true);
    else setConnectingMister(true);
  }
  /**
   * Jogo no ShmupX Emulator com o vídeo no Monitor CRT no MiSTer (sem GPU): o MiSTer tem que estar
   * conectado (importado em MiSTer FPGA) e respondendo na rede. Outros casos: pronto.
   */
  async function misterTvReady(): Promise<boolean> {
    if (target !== "emulator" || readEmulatorSettings().resolution !== "mister") return true;
    const host = readMisterLibrary()?.host?.trim();
    if (!host) return false;
    return (await checkMister(host)) === null;
  }
  /** Ranked Mode: gasta 1 ficha, grava e vale ranking; com Live On, abre o jogo já transmitindo. */
  function playRanked() {
    setChoosing(false);
    ranked.setLiveError(null);
    const kind = withLive ? "live" : "ranked";
    if (target && (kind === "ranked" || target !== "mister")) launcher.playNow(kind, target, mode);
    else launcher.play(kind);
  }
  /** Event Mode: como o Ranked, valendo no evento (no modo de jogo do evento). */
  function playEvent(event: ClientEvent) {
    setChoosing(false);
    ranked.setLiveError(null);
    if (!target) return;
    launcher.playNow(withLive ? "live" : "ranked", target, event.mode, event.id);
  }
  /** Training Mode: sem ficha, sem ranking, sem gravação e sem live. */
  function playTraining() {
    setChoosing(false);
    if (target) launcher.playNow("training", target, mode);
    else launcher.play("training");
  }
  // Ranked Mode indisponível: jogo sem script de validação, no MiSTer sem leitura de placar, ou sem
  // fichas (o treino continua).
  const rankedBlocked = comingSoon
    ? t("Em breve: o Play Ranked fica disponível quando o jogo tiver o script de validação.")
    : target === "mister" && !room.rankedMister ? t(RANKED_MISTER_OFF)
    : credits !== null && credits < 1 ? t("Sem fichas: o Ranked Mode precisa de 1 ficha.") : null;
  // Event Mode: um cartão por evento em que o jogador se inscreveu e que vale neste jogo.
  const { events } = useEvents(Boolean(uid));
  const eventChoices: EventChoice[] = playableEvents(events, room).map((event) => ({
    event,
    blocked: comingSoon ? t("Em breve: o jogo ainda não tem o script de validação.")
      : target === "mister" ? t("No MiSTer, as partidas de evento ainda não valem: jogue no PC.")
      : !eventRunning(event) ? (event.starts_at && Date.parse(event.starts_at) > Date.now()
        ? t("O evento começa em {date}.", { date: new Date(event.starts_at).toLocaleString([], { day: "2-digit", month: "2-digit", hour: "2-digit", minute: "2-digit" }) })
        : t("O evento já terminou."))
      : credits !== null && credits < 1 ? t("Sem fichas: cada partida do evento gasta 1 ficha.") : null,
  }));

  const coin = (
    <CreditsBadge uid={uid} className="room-credits" spin={coinSpin} onPlay={() => void insertCoin()} live={withLive}
      playDisabled={launcher.isLaunching || busy || (liveOn && !liveSwitch)}
      playTitle={liveSwitch ? t("A live continua: o jogo abre na mesma janela e a partida entra na live.") : liveOn && !liveHere ? t("Há uma live em andamento em outra sala.") : t(eventChoices.length > 0 ? "Clique na ficha para jogar: Training Mode, Ranked Mode ou o evento." : "Clique na ficha para jogar: Training Mode ou Ranked Mode.")} />
  );
  const misterDialog = connectingMister && <MisterConnectDialog onClose={() => setConnectingMister(false)} onConnected={() => { setConnectingMister(false); setChoosing(true); }} />;
  const dialog = choosing && <PlayModeDialog game={room.title} mode={mode} platform={target} withLive={withLive} livePublic={prefs.public} rankedBlocked={rankedBlocked} rankingSoon={comingSoon} events={eventChoices} onTraining={playTraining} onRanked={playRanked} onEvent={playEvent} onClose={() => setChoosing(false)} />;
  const recordGameplay = useRecordGameplay();
  const savedDifficulty = useDifficulty();
  const { players: clearedBy } = useOneCreditClears(HARD_RELEASED ? room.id : "");
  const hasOneCredit = Boolean(uid && clearedBy.has(uid));
  // A saved HARD does not carry over to a game the player has not cleared.
  const difficulty = difficultyBlock(savedDifficulty, hasOneCredit) ? "normal" : savedDifficulty;
  // Com a live ligada, a partida não grava no PC (a live fica no YouTube): o interruptor desabilita.
  const liveSwitchOn = liveHereOn ? true : withLive;
  const options = (
      <div className="room-coin-actions">
        {liveHereOn && (
          <button type="button" className="room-action live-action is-on" onClick={() => void ranked.stop()} disabled={live.state.status === "ending"}>
            <span className="action-icon is-square" aria-hidden="true" />{liveLabel}
          </button>
        )}
        {/* Como a partida valendo ranking vai acontecer: com ou sem live, e quem pode assistir. */}
        <div className="ranked-options" role="group" aria-label={t("Opções do Play Ranked")}>
          <div className="room-setup-group">
            <span id={`${uidLabel}-difficulty`}>{t("Dificuldade")}</span>
            <div className="room-chips" role="radiogroup" aria-labelledby={`${uidLabel}-difficulty`}>
              {DIFFICULTIES.map((d) => (
                <button key={d.id} type="button" role="radio" aria-checked={difficulty === d.id} disabled={busy || liveOn || difficultyBlock(d.id, hasOneCredit) !== null}
                  title={difficultyHint(d.id, hasOneCredit) && t(difficultyHint(d.id, hasOneCredit)!)} onClick={() => setDifficulty(d.id)}>
                  {d.label}{difficultyBlock(d.id, hasOneCredit) === "soon" && <small className="room-chip-soon">{t("Em breve")}</small>}
                </button>
              ))}
            </div>
          </div>
          {SHOW_LIVE_AND_RECORD_OPTIONS && <div className="ranked-switches">
            <div className="room-setup-group">
              <span id={`${uidLabel}-live`}>{t("Live no YouTube")}</span>
              <ToggleSwitch on={liveSwitchOn} disabled={optionsLocked} labelledBy={`${uidLabel}-live`} title={liveUnavailable ?? undefined}
                onChange={(on) => setLivePrefs({ on })} />
            </div>
            {/* Gravar gameplay: em breve (desligado e sem como ligar; RECORD_GAMEPLAY_SOON). */}
            <div className="room-setup-group">
              <span id={`${uidLabel}-record`} className="record-soon-label">{t("Gravar gameplay")}{RECORD_GAMEPLAY_SOON && <i className="coming-soon-tag">{t("Em breve")}</i>}</span>
              <ToggleSwitch on={!RECORD_GAMEPLAY_SOON && recordGameplay === true} disabled={RECORD_GAMEPLAY_SOON || liveSwitchOn || recordGameplay === null || busy} offWhenDisabled={RECORD_GAMEPLAY_SOON || liveSwitchOn}
                labelledBy={`${uidLabel}-record`}
                title={RECORD_GAMEPLAY_SOON ? t("Em breve") : liveSwitchOn ? t("Com a live ligada, a partida fica no YouTube e não grava no computador.") : t("Grava o vídeo da partida no seu computador (Configurações › Armazenamento).")}
                onChange={(on) => void setRecordGameplay(on).catch(() => undefined)} />
            </div>
          </div>}
          {/* "On" sem como transmitir (MiSTer ou sem canal): explica aqui, e o Play Ranked segue sem live. */}
          {liveUnavailable && !comingSoon && prefs.on && <p className="ranked-options-note" role="status">{liveUnavailable}</p>}
        </div>
      </div>
  );

  if (compact) {
    return <div className="room-header-side is-compact">{coin}{setup}{dialog}{misterDialog}{options}</div>;
  }
  return (
    <div className="room-header-side">
      <div className="room-side-stack">{setup}{options}</div>
      {coin}
      {dialog}
      {misterDialog}
    </div>
  );
}
