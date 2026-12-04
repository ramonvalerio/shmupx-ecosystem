import { useSyncExternalStore } from "react";
import { collection, doc, getDocs, onSnapshot, query, runTransaction, serverTimestamp, updateDoc, where, type Timestamp } from "firebase/firestore";
import { invoke } from "@tauri-apps/api/core";
import { db } from "../auth/firebase";
import type { GameRoom } from "../types/room";
import { romsFor, systemFor } from "./emulatorLibrary";
import { emulatorVideoForLaunch } from "./emulatorSettings";
import { readEmulatorControls } from "./emulatorControls";

/**
 * Treino em dupla online: clique direito num jogador da sala › Convidar para jogar. Os dois jogam o
 * mesmo jogo no ShmupX Emulator, cada um no seu PC (quem convidou é o jogador 1). Só no treino: não
 * vale ranking nem gasta ficha.
 *
 * Sessão em `netplaySessions/{id}` (só os dois leem):
 *   invited  → o anfitrião convidou;
 *   accepted → o convidado aceitou e publicou os endereços dele (`guest`);
 *   ready    → o anfitrião publicou os dele (`host`) e abriu o motor; o convidado abre o dele;
 *   declined / canceled / ended / failed → acabou (`active: false`, `reason`).
 * Os motores se conectam direto (UDP, rede local ou endereço público visto pelo STUN) e trocam só
 * os controles, com rollback (shmupx-engine/docs/NETPLAY.md).
 */

export type NetplayStatus = "invited" | "accepted" | "declined" | "canceled" | "ready" | "ended" | "failed";

export interface NetplaySide {
  port: number;
  candidates: string[];
}

export interface NetplaySession {
  id: string;
  hostUid: string;
  guestUid: string;
  gameId: string;
  title: string;
  key: string;
  status: NetplayStatus;
  active: boolean;
  createdAt: number;
  host?: NetplaySide;
  guest?: NetplaySide;
  reason?: string;
}

/** Depois de aceito, o anfitrião tem esse tempo para abrir o motor. */
export const READY_TTL_MS = 45_000;

const COLLECTION = "netplaySessions";

/**
 * Jogos liberados para a dupla (ids do Lab): passam no SyncTest e no teste entre dois motores
 * (shmupx-engine/docs/NETPLAY.md). Só eles mostram o "Convidar para jogar", e só com o ROM no `roms.json`.
 */
export const NETPLAY_GAMES = new Set<string>(["aero-fighters-2", "battle-garegga", "carrier-air-wing", "dodonpachi", "batsugun", "grind-stormer", "andro-dunos", "raiden-dx", "samurai-aces", "zed-blade", "ketsui", "dodonpachi-dai-ou-jou"]);

export function netplayCertified(room: GameRoom): boolean {
  return NETPLAY_GAMES.has(room.id) && romsFor(room).length > 0;
}

function sessionFrom(id: string, data: Record<string, unknown>): NetplaySession | null {
  if (typeof data.hostUid !== "string" || typeof data.guestUid !== "string" || typeof data.key !== "string" || typeof data.gameId !== "string") return null;
  const side = (value: unknown): NetplaySide | undefined => {
    const v = value as { port?: unknown; candidates?: unknown } | undefined;
    return v && typeof v.port === "number" && Array.isArray(v.candidates) ? { port: v.port, candidates: v.candidates.filter((c): c is string => typeof c === "string") } : undefined;
  };
  return {
    id,
    hostUid: data.hostUid,
    guestUid: data.guestUid,
    gameId: data.gameId,
    title: typeof data.title === "string" ? data.title : data.gameId,
    key: data.key,
    status: (typeof data.status === "string" ? data.status : "failed") as NetplayStatus,
    active: data.active === true,
    createdAt: (data.createdAt as Timestamp | null)?.toMillis?.() ?? Date.now(),
    host: side(data.host),
    guest: side(data.guest),
    reason: typeof data.reason === "string" ? data.reason : undefined,
  };
}

function randomKey(): string {
  const bytes = new Uint8Array(16);
  crypto.getRandomValues(bytes);
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

/**
 * Convida `guest` para jogar o jogo da sala em dupla. O convite não tem prazo: fica pendente até ser
 * aceito, recusado, cancelado ou substituído. Um convite novo substitui os pendentes do anfitrião (de
 * qualquer jogador), na mesma gravação: ou tudo vale, ou nada muda.
 */
export async function createInvite(hostUid: string, guestUid: string, room: GameRoom): Promise<string> {
  const pending = await getDocs(query(collection(db, COLLECTION), where("hostUid", "==", hostUid), where("active", "==", true)));
  const ref = doc(collection(db, COLLECTION));
  await runTransaction(db, async (transaction) => {
    const invited = pending.docs.filter((d) => d.data().status === "invited");
    const current = await Promise.all(invited.map((d) => transaction.get(d.ref)));
    for (const snapshot of current) {
      if (snapshot.exists() && snapshot.data().status === "invited") {
        transaction.update(snapshot.ref, { status: "canceled", active: false, reason: "replaced", updatedAt: serverTimestamp() });
      }
    }
    transaction.set(ref, {
      hostUid,
      guestUid,
      gameId: room.id,
      title: room.title.slice(0, 128),
      key: randomKey(),
      status: "invited",
      active: true,
      createdAt: serverTimestamp(),
    });
  });
  return ref.id;
}

export async function updateSession(id: string, change: Partial<Pick<NetplaySession, "status" | "active" | "reason" | "host" | "guest">>) {
  await updateDoc(doc(db, COLLECTION, id), { ...change, updatedAt: serverTimestamp() });
}

/** Encerra a sessão (sem erro se ela já tiver acabado ou sumido). */
export async function finishSession(id: string, status: Extract<NetplayStatus, "declined" | "canceled" | "ended" | "failed">, reason?: string) {
  await updateSession(id, { status, active: false, ...(reason ? { reason: reason.slice(0, 64) } : {}) }).catch((error) => console.warn("dupla: falha ao encerrar a sessão:", error));
}

/** Sessões ativas em que o jogador é anfitrião ou convidado (tempo real). */
export function watchSessions(uid: string, onChange: (sessions: NetplaySession[]) => void): () => void {
  const lists: Record<"host" | "guest", NetplaySession[]> = { host: [], guest: [] };
  const emit = () => onChange([...lists.host, ...lists.guest]);
  const listen = (role: "host" | "guest") => onSnapshot(
    query(collection(db, COLLECTION), where(role === "host" ? "hostUid" : "guestUid", "==", uid), where("active", "==", true)),
    (snapshot) => {
      lists[role] = snapshot.docs.map((d) => sessionFrom(d.id, d.data())).filter((s): s is NetplaySession => s !== null);
      emit();
    },
    (error) => console.warn(`dupla: falha ao ouvir as sessões (${role}):`, error),
  );
  const stops = [listen("host"), listen("guest")];
  return () => stops.forEach((stop) => stop());
}

/** Porta UDP do motor e os endereços para o parceiro chegar nela (rede local e público pelo STUN). */
export async function prepareSide(): Promise<NetplaySide & { publicAddress: string | null }> {
  const result = await invoke<{ porta: number; candidatos: string[]; publico: string | null }>("dupla_preparar");
  return { port: result.porta, candidates: result.candidatos.slice(0, 6), publicAddress: result.publico };
}

/** Abre o jogo no ShmupX Emulator, no treino, conectado ao parceiro. */
export async function launchNetplay(room: GameRoom, role: "host" | "guest", mine: NetplaySide, partner: NetplaySide, key: string) {
  await invoke("inicializar_jogo_emulador", {
    jogoId: room.id,
    roms: romsFor(room),
    sistema: systemFor(room),
    treino: true,
    janela: false,
    motorVideo: emulatorVideoForLaunch(),
    motorControles: readEmulatorControls(),
    dupla: { modo: role, porta: mine.port, parceiros: partner.candidates, chave: key },
  });
}

/** Evento do motor na dupla (`SHMUPX_NETPLAY {...}`). */
export interface NetplayEngineEvent {
  pid: number;
  evento: { event: string; reason?: string; rtt?: number; delay?: number; frame?: number; [key: string]: unknown };
}

/** Parceiro da dupla em andamento neste Client (o jogo já aberto), para a lista de jogadores da sala. */
export interface NetplayPartner {
  gameId: string;
  uid: string;
  name: string;
}
let partner: NetplayPartner | null = null;
const partnerListeners = new Set<() => void>();
const subscribePartnerListeners = (listener: () => void) => { partnerListeners.add(listener); return () => { partnerListeners.delete(listener); }; };
export function setNetplayPartner(next: NetplayPartner | null) {
  if (partner?.gameId === next?.gameId && partner?.uid === next?.uid && partner?.name === next?.name) return;
  partner = next;
  partnerListeners.forEach((listener) => listener());
}
export function useNetplayPartner(): NetplayPartner | null {
  return useSyncExternalStore(subscribePartnerListeners, () => partner);
}

/** What became of an invite shown in the room chat. */
export type InviteOutcome = "pending" | "accepted" | "declined" | "canceled" | "closed";

/** An invite in the room chat of the two players, kept after the answer. `sent`: by this player. */
export interface ChatInvite {
  session: NetplaySession;
  sent: boolean;
  outcome: InviteOutcome;
}

/** The outcome after the session reaches `status`. An accepted invite stays accepted, whatever happens to the match later. */
export function inviteOutcome(previous: InviteOutcome, status: string): InviteOutcome {
  if (previous === "accepted" || status === "accepted" || status === "ready") return "accepted";
  if (status === "invited") return "pending";
  return status === "declined" || status === "canceled" ? status : "closed";
}

/**
 * Convites recebidos pendentes, para o sininho também mostrar Aceitar/Recusar. O NetplayCenter (no App)
 * publica; o sininho lê. `busy` = este Client já está numa dupla (o convite espera, sem aceitar).
 */
export interface NetplayInvites {
  invites: NetplaySession[];
  /** Convite enviado por este jogador, ainda sem resposta. */
  outgoing: { partner: string; title: string } | null;
  busy: boolean;
  /** Invites sent and received since the Client opened, for the room chat. */
  log: ChatInvite[];
  accept: (session: NetplaySession) => void;
  decline: (session: NetplaySession) => void;
  cancel: (session: NetplaySession) => void;
  cancelOutgoing: () => void;
}
export const noInvites: NetplayInvites = { invites: [], outgoing: null, busy: false, log: [], accept: () => {}, decline: () => {}, cancel: () => {}, cancelOutgoing: () => {} };
let invites: NetplayInvites = noInvites;
const inviteListeners = new Set<() => void>();
const subscribeInviteListeners = (listener: () => void) => { inviteListeners.add(listener); return () => { inviteListeners.delete(listener); }; };
export function publishNetplayInvites(next: NetplayInvites) {
  invites = next;
  inviteListeners.forEach((listener) => listener());
}
export function useNetplayInvites(): NetplayInvites {
  return useSyncExternalStore(subscribeInviteListeners, () => invites);
}
