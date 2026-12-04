import { useEffect, useRef, useState } from "react";
import { doc, onSnapshot } from "firebase/firestore";
import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { useI18n } from "../i18n";
import { db } from "../auth/firebase";
import type { GameRoom } from "../types/room";
import { useEmulatorLibrary } from "../data/emulatorLibrary";
import { nickOf, usePublicProfiles } from "../data/publicProfile";
import {
  createInvite, finishSession, inviteOutcome, launchNetplay, noInvites, prepareSide, publishNetplayInvites, READY_TTL_MS, setNetplayPartner, updateSession, useNetplayInvites, watchSessions,
  type ChatInvite, type NetplayEngineEvent, type NetplaySession, type NetplaySide,
} from "../data/netplay";
import { useNetplayChat } from "../data/useNetplayChat";
import { useDialogFocus } from "./useDialogFocus";
import DialogClose from "./DialogClose";

const INVITE_EVENT = "shmupx:netplay-invite";
/** Invites kept in the room chat. */
const MAX_LOGGED = 30;

/** Clique direito › Convidar para jogar: o NetplayCenter (montado no App) cuida do resto. */
export function inviteToPlay(guest: { uid: string; name: string }, room: GameRoom) {
  window.dispatchEvent(new CustomEvent(INVITE_EVENT, { detail: { guest, room } }));
}

type Translate = ReturnType<typeof useI18n>["t"];

/** Dupla em andamento neste Client (uma por vez). */
interface Flow {
  sessionId: string;
  role: "host" | "guest";
  partnerUid: string;
  room: GameRoom;
  phase: "waiting" | "preparing" | "launching" | "connecting" | "playing";
  side?: NetplaySide;
  createdAt: number;
  /** Engine process of this match, once it opens. */
  pid?: number;
  rtt?: number;
  unstable?: boolean;
}

interface Notice {
  title: string;
  text: string;
  steps: string[];
}

/** The partner closed the game or dropped in the middle of the match: this player keeps playing. */
function partnerGoneNotice(reason: string, partner: string, t: Translate): { notice: Notice; overGame: string } {
  const timedOut = reason === "timeout";
  return {
    notice: {
      title: timedOut ? t("A conexão com {name} caiu", { name: partner }) : t("{name} saiu da partida", { name: partner }),
      text: t("Você continua jogando. Feche o jogo quando quiser parar."),
      steps: [],
    },
    overGame: timedOut ? t("A conexão com {name} caiu. Você continua jogando.", { name: partner }) : t("{name} saiu da partida. Você continua jogando.", { name: partner }),
  };
}

/** O que dizer ao jogador quando a dupla acaba ou não começa: sem termos de rede (o motivo técnico fica no log). */
function noticeFor(reason: string, partner: string, game: string, t: Translate): Notice | null {
  switch (reason) {
    case "declined":
      return { title: t("{name} recusou o convite", { name: partner }), text: t("Tente convidar de novo mais tarde."), steps: [] };
    case "busy":
      return { title: t("{name} já está em outra partida", { name: partner }), text: t("Espere a partida terminar e convide de novo."), steps: [] };
    case "no_rom":
      return { title: t("{name} não tem {game}", { name: partner, game }), text: t("Para jogar em dupla, os dois precisam ter o jogo no ShmupX Emulator."), steps: [] };
    case "partner_left":
      return { title: t("{name} saiu da partida", { name: partner }), text: t("O treino em dupla terminou."), steps: [] };
    case "timeout":
      return {
        title: t("A conexão com {name} caiu", { name: partner }),
        text: t("O computador de {name} parou de responder.", { name: partner }),
        steps: [t("Confiram se a internet dos dois está funcionando."), t("Depois, convide de novo.")],
      };
    case "connect_failed":
    case "ready_timeout":
      return {
        title: t("Não deu para conectar com {name}", { name: partner }),
        text: t("Os dois computadores não conseguiram se encontrar pela internet."),
        steps: [
          t("Confiram se a internet dos dois está funcionando e tentem de novo."),
          t("Se o Windows perguntar se o ShmupX Emulator pode usar a rede, clique em Permitir."),
          t("Se continuar, desligue e ligue o aparelho da internet (roteador) e tente de novo."),
        ],
      };
    case "version_mismatch":
      return {
        title: t("Vocês estão com versões diferentes do ShmupX"),
        text: t("Para jogar em dupla, os dois precisam estar com a mesma versão."),
        steps: [t("Os dois atualizam o ShmupX Client para a versão mais nova."), t("Depois, convide de novo.")],
      };
    case "rom_mismatch":
    case "state_mismatch":
      return {
        title: t("O {game} de vocês é diferente", { game }),
        text: t("Os dois precisam ter exatamente o mesmo ROM do jogo."),
        steps: [t("Confiram se os dois usam o mesmo arquivo de ROM de {game}.", { game })],
      };
    case "needs_update":
      return {
        title: t("Atualize o ShmupX Client"),
        text: t("Esta versão do ShmupX Emulator ainda não tem o treino em dupla."),
        steps: [t("Atualize o ShmupX Client para a versão mais nova e tente de novo.")],
      };
    case "launch_failed":
      return {
        title: t("O jogo não abriu"),
        text: t("Algo impediu {game} de abrir agora.", { game }),
        steps: [t("Confira se o jogo abre no Play Training."), t("Depois, convide de novo.")],
      };
    // A canceled invite needs no dialog: the invite card in the chat of both players already says it.
    case "canceled":
    case "local_exit":
    case "closed":
    case "replaced":
      return null;
    default:
      return { title: t("O treino em dupla terminou"), text: t("A partida com {name} foi encerrada.", { name: partner }), steps: [] };
  }
}

/**
 * Treino em dupla online, para o Client todo: convites recebidos e o enviado (publicados no store que
 * o chat da sala e o sininho mostram, ver `NetplayInviteCards`), a abertura do motor nos dois PCs e os
 * avisos da conexão.
 */
export default function NetplayCenter({ me, rooms }: { me: { uid: string }; rooms: GameRoom[] }) {
  const { t } = useI18n();
  const emulator = useEmulatorLibrary();
  const [incoming, setIncoming] = useState<NetplaySession[]>([]);
  const [flow, setFlowState] = useState<Flow | null>(null);
  const [notice, setNotice] = useState<Notice | null>(null);
  const [log, setLog] = useState<ChatInvite[]>([]);
  const flowRef = useRef<Flow | null>(null);
  const roomsRef = useRef(rooms);
  roomsRef.current = rooms;
  const ownsRef = useRef(emulator.owns);
  ownsRef.current = emulator.owns;
  const handled = useRef(new Set<string>());
  // Com o jogo aberto, a lista de jogadores da sala mostra "Jogando X com <parceiro>".
  const partnerGame = flow && (flow.phase === "connecting" || flow.phase === "playing") ? flow.room.id : null;
  const partnerUid = partnerGame ? flow!.partnerUid : null;
  const partners = usePublicProfiles(flow ? [flow.partnerUid] : []);
  const nameOf = (f: Flow) => nickOf(partners, f.partnerUid);
  const partnerName = partnerGame ? nameOf(flow!) : null;
  useNetplayChat({
    myUid: me.uid,
    sessionId: partnerGame ? flow!.sessionId : null,
    partnerUid: flow?.partnerUid ?? null,
    partnerName: flow ? nameOf(flow) : null,
    pid: partnerGame ? flow!.pid ?? null : null,
    playing: flow?.phase === "playing",
  });
  useEffect(() => {
    setNetplayPartner(partnerGame && partnerUid && partnerName ? { gameId: partnerGame, uid: partnerUid, name: partnerName } : null);
  }, [partnerGame, partnerUid, partnerName]);
  useEffect(() => () => setNetplayPartner(null), []);

  function setFlow(next: Flow | null | ((current: Flow | null) => Flow | null)) {
    const value = typeof next === "function" ? next(flowRef.current) : next;
    flowRef.current = value;
    setFlowState(value);
  }

  function end(reason: string, status: "declined" | "canceled" | "ended" | "failed" = "ended") {
    const current = flowRef.current;
    if (!current) return;
    setFlow(null);
    void finishSession(current.sessionId, status, reason);
    const text = noticeFor(reason, nameOf(current), current.room.title, t);
    if (text) setNotice(text);
  }

  // Prazo: o convidado aceitou e o anfitrião não abriu o motor a tempo. (O convite em si não expira.)
  const preparingSince = flow?.role === "guest" && flow.phase === "preparing" ? flow.createdAt : null;
  useEffect(() => {
    if (preparingSince === null) return;
    const timer = window.setTimeout(() => {
      const current = flowRef.current;
      if (current?.role === "guest" && current.phase === "preparing") end("ready_timeout", "failed");
    }, Math.max(0, READY_TTL_MS - (Date.now() - preparingSince)));
    return () => window.clearTimeout(timer);
  }, [preparingSince]);

  function track(session: NetplaySession, sent: boolean) {
    setLog((current) => current.some((invite) => invite.session.id === session.id) ? current : [...current, { session, sent, outcome: "pending" as const }].slice(-MAX_LOGGED));
  }

  // Convites recebidos (as sessões ativas em que este jogador é o convidado).
  useEffect(() => {
    setLog([]);
    if (!me.uid) return;
    return watchSessions(me.uid, (sessions) => {
      const received = sessions.filter((s) => s.guestUid === me.uid && s.status === "invited");
      setIncoming(received);
      received.forEach((session) => track(session, false));
    });
  }, [me.uid]);

  // Invites still waiting for an answer: each follows its session until it is accepted, declined,
  // canceled or replaced, so the chat card of both players shows what happened.
  const waitingIds = log.filter((invite) => invite.outcome === "pending").map((invite) => invite.session.id).join(",");
  useEffect(() => {
    const stops = waitingIds.split(",").filter(Boolean).map((id) => onSnapshot(doc(db, "netplaySessions", id), (snapshot) => {
      if (!snapshot.exists() && snapshot.metadata.fromCache) return;
      const status = (snapshot.data()?.status as string | undefined) ?? "failed";
      setLog((current) => current.map((invite) => {
        if (invite.session.id !== id) return invite;
        const outcome = inviteOutcome(invite.outcome, status);
        return outcome === invite.outcome ? invite : { ...invite, outcome };
      }));
    }, (error) => console.warn("netplay: failed to follow the invite:", error)));
    return () => stops.forEach((stop) => stop());
  }, [waitingIds]);

  // A sessão da dupla em andamento: respostas do parceiro e a vez de abrir o motor.
  const sessionId = flow?.sessionId ?? null;
  useEffect(() => {
    if (!sessionId) return;
    return onSnapshot(doc(db, "netplaySessions", sessionId), (snapshot) => {
      const current = flowRef.current;
      if (!current || current.sessionId !== sessionId) return;
      const data = snapshot.data();
      if (!data) { setFlow(null); return; }
      const status = data.status as string;
      const reason = typeof data.reason === "string" ? data.reason : status;
      if (!data.active) {
        // O parceiro encerrou: recusou, cancelou ou a partida dele terminou.
        if (current.phase === "playing" || current.phase === "connecting") return; // o motor avisa pelo próprio evento
        setFlow(null);
        const text = noticeFor(reason, nameOf(current), current.room.title, t);
        if (text) setNotice(text);
        return;
      }
      if (current.role === "host" && status === "accepted" && current.phase === "waiting" && data.guest) {
        void hostStart(current, data.guest as NetplaySide, data.key as string);
      }
      if (current.role === "guest" && status === "ready" && current.phase === "preparing" && data.host && current.side) {
        void guestStart(current, current.side, data.host as NetplaySide, data.key as string);
      }
    }, (error) => console.warn("dupla: falha ao ouvir a sessão:", error));
  }, [sessionId]);

  // Clique direito › Convidar para jogar. Um convite novo substitui o que ainda estiver esperando
  // resposta: `createInvite` cancela os pendentes deste anfitrião (`replaced`, sem aviso) junto com a
  // criação do novo. Se falhar, o anterior continua valendo.
  useEffect(() => {
    const onInvite = (event: Event) => {
      const { guest, room } = (event as CustomEvent<{ guest: { uid: string; name: string }; room: GameRoom }>).detail;
      if (!me.uid) return;
      const current = flowRef.current;
      if (current && current.phase !== "waiting") return;
      void (async () => {
        try {
          const id = await createInvite(me.uid, guest.uid, room);
          const createdAt = Date.now();
          setFlow({ sessionId: id, role: "host", partnerUid: guest.uid, room, phase: "waiting", createdAt });
          track({ id, hostUid: me.uid, guestUid: guest.uid, gameId: room.id, title: room.title, key: "", status: "invited", active: true, createdAt }, true);
        } catch (error) {
          console.warn("dupla: falha ao criar o convite:", error);
          setNotice({ title: t("O convite não foi enviado"), text: t("Confira a internet e tente de novo."), steps: [] });
        }
      })();
    };
    window.addEventListener(INVITE_EVENT, onInvite);
    return () => window.removeEventListener(INVITE_EVENT, onInvite);
  }, [me.uid]);

  // Eventos do motor na dupla: conexão, ping e o fim da partida.
  useEffect(() => {
    const stopEvents = listen<NetplayEngineEvent>("dupla://evento", (event) => {
      const current = flowRef.current;
      // A previous match's engine (still open, playing alone) must not touch the new one.
      if (!current || (current.pid !== undefined && current.pid !== event.payload.pid)) return;
      const e = event.payload.evento;
      switch (e.event) {
        case "connecting":
          setFlow({ ...current, phase: "connecting", pid: event.payload.pid });
          break;
        case "connected":
        case "running":
          setFlow({ ...current, phase: "playing", rtt: typeof e.rtt === "number" ? e.rtt : current.rtt, unstable: false });
          break;
        case "stats":
          if (typeof e.rtt === "number") setFlow({ ...current, rtt: e.rtt });
          break;
        case "unstable":
          setFlow({ ...current, unstable: true });
          break;
        case "stable":
          setFlow({ ...current, unstable: false });
          break;
        case "partner_gone":
          continueAlone(current, typeof e.reason === "string" ? e.reason : "partner_left", event.payload.pid);
          break;
        case "ended":
          end(typeof e.reason === "string" ? e.reason : "ended");
          break;
      }
    });
    const stopLaunched = listen<{ game_id: string; pid: number; treino: boolean }>("emulator://game-launched", (event) => {
      const current = flowRef.current;
      if (current?.phase === "launching" && event.payload.treino && event.payload.game_id === current.room.id) setFlow({ ...current, pid: event.payload.pid });
    });
    // O motor fechou sem avisar o fim (janela fechada, falha): a sessão acaba. Only this match's
    // engine counts: the game it replaced closes while the new one is still opening.
    const stopExit = listen<{ pid: number }>("treino://encerrado", (event) => {
      const current = flowRef.current;
      if (current && current.pid === event.payload.pid) end("closed");
    });
    return () => {
      void stopEvents.then((stop) => stop());
      void stopLaunched.then((stop) => stop());
      void stopExit.then((stop) => stop());
    };
  }, []);

  /** The session is over, but the game stays open: it only closes when this player closes it. */
  function continueAlone(current: Flow, reason: string, pid: number) {
    setFlow(null);
    void finishSession(current.sessionId, "ended", reason === "timeout" ? "timeout" : "partner_left");
    const { notice: text, overGame } = partnerGoneNotice(reason, nameOf(current), t);
    setNotice(text);
    // The player is looking at the game, not at the Client.
    invoke("emulator_show_message", { pid, message: overGame }).catch((error) => console.warn("netplay: failed to show the message over the game:", error));
  }

  async function hostStart(current: Flow, guest: NetplaySide, key: string) {
    setFlow({ ...current, phase: "preparing" });
    const still = () => flowRef.current?.sessionId === current.sessionId;
    try {
      const side = await prepareSide();
      if (!still()) return;
      await updateSession(current.sessionId, { status: "ready", host: { port: side.port, candidates: side.candidates } });
      if (!still()) return;
      setFlow((f) => (f?.sessionId === current.sessionId ? { ...f, phase: "launching", side } : f));
      await launchNetplay(current.room, "host", side, guest, key);
    } catch (error) {
      console.warn("dupla: o anfitrião não abriu o motor:", error);
      if (still()) end(String(error).includes("treino em dupla") ? "needs_update" : "launch_failed", "failed");
    }
  }

  async function guestStart(current: Flow, mine: NetplaySide, host: NetplaySide, key: string) {
    setFlow({ ...current, phase: "launching" });
    try {
      await launchNetplay(current.room, "guest", mine, host, key);
    } catch (error) {
      console.warn("dupla: o convidado não abriu o motor:", error);
      end(String(error).includes("treino em dupla") ? "needs_update" : "launch_failed", "failed");
    }
  }

  async function accept(session: NetplaySession) {
    // Jogando (ou em outra dupla): o convite fica pendente até este Client ficar livre.
    if (flowRef.current) return;
    handled.current.add(session.id);
    const room = roomsRef.current.find((r) => r.id === session.gameId);
    if (!room || !ownsRef.current(room)) {
      void finishSession(session.id, "failed", "no_rom");
      setNotice({ title: t("Você não tem {game}", { game: session.title }), text: t("Para jogar em dupla, importe o jogo no ShmupX Emulator em Importar jogos."), steps: [] });
      return;
    }
    const next: Flow = { sessionId: session.id, role: "guest", partnerUid: session.hostUid, room, phase: "preparing", createdAt: Date.now() };
    setFlow(next);
    const still = () => flowRef.current?.sessionId === session.id;
    try {
      const side = await prepareSide();
      if (!still()) return;
      setFlow((f) => (f?.sessionId === session.id ? { ...f, side } : f));
      await updateSession(session.id, { status: "accepted", guest: { port: side.port, candidates: side.candidates } });
    } catch (error) {
      console.warn("dupla: falha ao aceitar:", error);
      if (still()) end("launch_failed", "failed");
    }
  }

  function decline(session: NetplaySession) {
    handled.current.add(session.id);
    void finishSession(session.id, "declined", "declined");
  }

  function cancel() {
    end("canceled", "canceled");
  }

  /** Cancel button of a sent invite in the chat. */
  function cancelInvite(session: NetplaySession) {
    if (flowRef.current?.sessionId === session.id) cancel();
    else void finishSession(session.id, "canceled", "canceled");
  }

  const pending = incoming.filter((s) => !handled.current.has(s.id));
  const busy = flow !== null;
  const outgoing = flow && flow.role === "host" && flow.phase === "waiting" ? { partner: nameOf(flow), title: flow.room.title } : null;

  // Convites para o sininho (`NetplayInviteCards`) e o chat da sala (`ChatFeed`): publicados só quando mudam. As
  // ações passam pelo ref, então leem sempre o estado atual.
  const actionsRef = useRef({ accept, decline, cancel, cancelInvite });
  actionsRef.current = { accept, decline, cancel, cancelInvite };
  const pendingKey = pending.map((s) => s.id).join(",");
  const logKey = log.map((invite) => `${invite.session.id}:${invite.outcome}`).join(",");
  useEffect(() => {
    publishNetplayInvites({
      invites: pending,
      outgoing,
      busy,
      log,
      accept: (session) => void actionsRef.current.accept(session),
      decline: (session) => actionsRef.current.decline(session),
      cancel: (session) => actionsRef.current.cancelInvite(session),
      cancelOutgoing: () => actionsRef.current.cancel(),
    });
  }, [pendingKey, logKey, busy, outgoing?.partner, outgoing?.title]);
  useEffect(() => () => publishNetplayInvites(noInvites), []);

  return <>
    {flow && flow.phase !== "waiting" && <NetplayStatus flow={flow} />}
    {notice && <NoticeDialog notice={notice} onClose={() => setNotice(null)} />}
  </>;
}

/**
 * Os convites de dupla como cartões, no sininho: o recebido (Aceitar/Recusar; com o
 * jogo aberto, fica pendente) e o enviado (Cancelar). Não bloqueiam a tela.
 */
export function NetplayInviteCards() {
  const { t } = useI18n();
  const { invites, outgoing, busy, accept, decline, cancelOutgoing } = useNetplayInvites();
  // Quem convidou: o nick do perfil público (convites antigos guardavam o nome completo).
  const profiles = usePublicProfiles(invites.map((s) => s.hostUid));
  return <>
    {invites.map((session) => (
      <section key={session.id} className="netplay-chat-card" role="status" aria-labelledby={`netplay-invite-${session.id}`}>
        <div className="netplay-chat-card-text">
          <h3 id={`netplay-invite-${session.id}`}>{t("{name} convidou você para jogar {game} em dupla", { name: nickOf(profiles, session.hostUid), game: session.title })}</h3>
          <p>{busy ? t("Você está em outra partida. O convite continua aqui até você terminar.") : t("Treino online: não vale ranking nem gasta ficha. Você é o jogador 2.")}</p>
        </div>
        <div className="netplay-chat-card-actions">
          <button type="button" className="netplay-chat-decline" onClick={() => decline(session)}>{t("Recusar")}</button>
          <button type="button" className="netplay-chat-accept" onClick={() => accept(session)} disabled={busy} title={busy ? t("Termine a partida atual para aceitar") : undefined}>{t("Aceitar e jogar")}</button>
        </div>
      </section>
    ))}
    {outgoing && (
      <section className="netplay-chat-card" role="status" aria-labelledby="netplay-wait-title">
        <div className="netplay-chat-card-text">
          <h3 id="netplay-wait-title">{t("Convite enviado para {name}", { name: outgoing.partner })}</h3>
          <p>{t("Esperando {name} aceitar para jogar {game} em dupla.", { name: outgoing.partner, game: outgoing.title })}</p>
        </div>
        <div className="netplay-chat-card-actions">
          <button type="button" className="netplay-chat-decline" onClick={cancelOutgoing}>{t("Cancelar convite")}</button>
        </div>
      </section>
    )}
  </>;
}

/** Aviso discreto no canto: abrindo, conectando, em dupla (com o ping) ou conexão instável. */
function NetplayStatus({ flow }: { flow: Flow }) {
  const { t } = useI18n();
  const name = nickOf(usePublicProfiles([flow.partnerUid]), flow.partnerUid);
  const [hidden, setHidden] = useState(false);
  useEffect(() => {
    setHidden(false);
    if (flow.phase !== "playing" || flow.unstable) return;
    const timer = window.setTimeout(() => setHidden(true), 6000);
    return () => window.clearTimeout(timer);
  }, [flow.phase, flow.unstable]);
  if (hidden) return null;
  const text = flow.unstable
    ? t("Conexão instável com {name}…", { name })
    : flow.phase === "playing"
    ? t("Em dupla com {name}", { name }) + (typeof flow.rtt === "number" ? ` · ${flow.rtt} ms` : "")
    : flow.phase === "connecting"
    ? t("Conectando com {name}…", { name })
    : t("Abrindo {game} em dupla com {name}…", { game: flow.room.title, name });
  return <div className={`netplay-status ${flow.unstable ? "is-unstable" : ""}`} role="status">{text}</div>;
}

function NoticeDialog({ notice, onClose }: { notice: Notice; onClose: () => void }) {
  const { t } = useI18n();
  const ref = useDialogFocus(true, onClose);
  return (
    <div className="controller-dialog-backdrop" onMouseDown={(event) => { if (event.target === event.currentTarget) onClose(); }}>
      <div ref={ref} role="alertdialog" aria-modal="true" aria-labelledby="netplay-notice-title" aria-describedby="netplay-notice-text" tabIndex={-1} className="controller-dialog close-room-dialog launch-problem-dialog">
        <header>
          <div>
            <h2 id="netplay-notice-title">{notice.title}</h2>
            <p id="netplay-notice-text">{notice.text}</p>
          </div>
          <DialogClose onClick={onClose} />
        </header>
        {notice.steps.length > 0 && <ol className="launch-problem-steps">{notice.steps.map((step) => <li key={step}>{step}</li>)}</ol>}
        <footer>
          <span />
          <button type="button" className="primary-action" onClick={onClose}>{t("Entendi")}</button>
        </footer>
      </div>
    </div>
  );
}
