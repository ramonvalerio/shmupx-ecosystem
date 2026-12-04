import { Fragment, memo, useEffect, useLayoutEffect, useRef, useState } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { useI18n } from "../i18n";
import { linkParts } from "../data/chatLinks";
import type { ChatMessage } from "../types/room";
import type { ChatStatus } from "../data/useRoomChat";
import { censor } from "../data/profanity";
import { avatarOf, nickOf, usePublicProfiles } from "../data/publicProfile";
import { REPORT_REASONS, reportMessage, useBlockedAuthors, type ReportReason } from "../data/chatSafety";
import { useNetplayInvites, type ChatInvite, type InviteOutcome, type NetplayInvites } from "../data/netplay";

interface ChatFeedProps {
  messages: ChatMessage[];
  status?: ChatStatus;
  error?: string | null;
  /** uid do jogador conectado: as mensagens dele aparecem destacadas. */
  playerId?: string;
  /** Sala do chat: com ela (e o jogador), cada mensagem de outro jogador ganha Denunciar e Bloquear. */
  roomId?: string;
  /** Texto quando não há mensagens (a visão "Só RobotX" tem o seu). */
  emptyText?: string;
  /** Netplay invites show among the messages, only to the two players: the sender and the invited one. */
  showInvites?: boolean;
}

const NO_INVITES: ChatInvite[] = [];

/** Menu aberto numa mensagem: escolher a ação, o motivo da denúncia ou confirmar o bloqueio. */
type Panel = { id: string; stage: "menu" | "report" | "block" | "busy" } | { id: string; stage: "done"; text: string; failed?: boolean };

/**
 * Horário da mensagem no formato do idioma: só a hora quando é de hoje; de outro dia, hora e data
 * (pt-BR: "15:55 20/11/2026"; en: "03:55 PM 11/20/2026"). Texto que não é data aparece como veio.
 */
function horario(timestamp: string, locale: string, agora = new Date()): string {
  const data = new Date(timestamp);
  if (Number.isNaN(data.getTime())) return timestamp;
  const hora = data.toLocaleTimeString(locale, { hour: "2-digit", minute: "2-digit" });
  if (data.toDateString() === agora.toDateString()) return hora;
  return `${hora} ${data.toLocaleDateString(locale, { day: "2-digit", month: "2-digit", year: "numeric" })}`;
}

/** Abre o link no navegador do sistema (nunca dentro do app). */
function openLink(url: string) {
  if (isTauri()) void invoke("chat_abrir_link", { url }).catch((error) => console.warn("falha ao abrir o link:", error));
  else window.open(url, "_blank", "noopener");
}

/** Texto da mensagem com os links clicáveis. */
function ChatText({ text }: { text: string }) {
  return <>{linkParts(text).map((part, index) => "url" in part
    ? <a key={index} className="chat-link" href={part.url} title={part.url} onClick={(event) => { event.preventDefault(); openLink(part.url); }}>{part.text}</a>
    : <Fragment key={index}>{part.text}</Fragment>)}</>;
}

// Só redesenha quando as mensagens (ou o estado do chat) mudam: a sala redesenha a cada atualização
// (presença, contagem da live) e a lista é a parte mais pesada dela.
export default memo(ChatFeed);

function ChatFeed({ messages, status = "ready", error, playerId, roomId, emptyText, showInvites }: ChatFeedProps) {
  const { t, locale } = useI18n();
  const feedRef = useRef<HTMLDivElement>(null);
  // Rolagem: o jogador está no fim (as novas aparecem sozinhas) ou leu mais acima (fica onde está).
  const atBottom = useRef(true);
  const savedTop = useRef(0);
  const placed = useRef(false);
  const count = useRef(0);
  const netplay = useNetplayInvites();
  // This room's invites, plus one waiting for an answer from any other room.
  const invites = showInvites ? netplay.log.filter((invite) => invite.session.gameId === roomId || (!invite.sent && invite.outcome === "pending")) : NO_INVITES;
  const inviteKey = invites.map((invite) => invite.session.id).join(",");
  count.current = messages.length + invites.length;
  // Avatar de cada autor (perfil público), atualizado quando alguém troca.
  const profiles = usePublicProfiles([...messages.map((m) => m.authorId ?? ""), ...invites.flatMap(({ session }) => [session.hostUid, session.guestUid])]);
  const { blocked, block, unblock } = useBlockedAuthors(playerId);
  const [panel, setPanel] = useState<Panel | null>(null);

  function onScroll() {
    const feed = feedRef.current;
    // Escondido (outra aba): o navegador zera a rolagem; a posição guardada continua valendo.
    if (!feed || feed.clientHeight === 0) return;
    savedTop.current = feed.scrollTop;
    atBottom.current = feed.scrollHeight - feed.scrollTop - feed.clientHeight < 48;
  }

  // Mensagens novas: a primeira leva vai direto ao fim (sem animação); depois, só desce sozinho se o
  // jogador já estava no fim ou se a mensagem é dele.
  useLayoutEffect(() => {
    const feed = feedRef.current;
    if (!feed || feed.clientHeight === 0 || messages.length === 0) return;
    const last = messages[messages.length - 1];
    const mine = Boolean(playerId && last.authorId === playerId && last.pending);
    if (!placed.current) {
      feed.scrollTop = feed.scrollHeight;
      placed.current = true;
    } else if (atBottom.current || mine) {
      feed.scrollTo({ top: feed.scrollHeight, behavior: "smooth" });
    }
  }, [messages, playerId]);

  // Convite novo para este jogador: o chat desce até ele, mesmo se estava lendo mais acima.
  const seenInvites = useRef("");
  useLayoutEffect(() => {
    const feed = feedRef.current;
    const previous = new Set(seenInvites.current.split(","));
    seenInvites.current = inviteKey;
    if (!feed || feed.clientHeight === 0 || !inviteKey.split(",").some((id) => id && !previous.has(id))) return;
    feed.scrollTo({ top: feed.scrollHeight, behavior: placed.current ? "smooth" : "auto" });
    placed.current = true;
  }, [inviteKey]);

  // Voltando para a sala (a tela estava escondida) ou mudando o tamanho da janela: o chat fica como
  // estava, no fim ou no ponto em que o jogador parou de ler.
  useEffect(() => {
    const feed = feedRef.current;
    if (!feed || typeof ResizeObserver === "undefined") return;
    let hidden = feed.clientHeight === 0;
    const observer = new ResizeObserver(() => {
      const nowHidden = feed.clientHeight === 0;
      if (!nowHidden) {
        if (atBottom.current) feed.scrollTop = feed.scrollHeight;
        else if (hidden) feed.scrollTop = savedTop.current;
        // As mensagens chegaram com a tela escondida: já estão no lugar.
        if (count.current > 0) placed.current = true;
      }
      hidden = nowHidden;
    });
    observer.observe(feed);
    return () => observer.disconnect();
  }, []);

  async function sendReport(message: ChatMessage, reason: ReportReason) {
    if (!playerId || !roomId) return;
    setPanel({ id: message.id, stage: "busy" });
    try {
      const outcome = await reportMessage(playerId, roomId, message, reason);
      setPanel({ id: message.id, stage: "done", text: outcome === "already" ? t("Você já denunciou esta mensagem.") : t("Denúncia enviada. A moderação do ShmupX vai analisar.") });
    } catch (failure) {
      console.warn("falha ao denunciar a mensagem:", failure);
      setPanel({ id: message.id, stage: "done", failed: true, text: t("Não foi possível enviar a denúncia. Tente de novo.") });
    }
  }

  async function confirmBlock(message: ChatMessage) {
    if (!message.authorId) return;
    setPanel({ id: message.id, stage: "busy" });
    try {
      await block(message.authorId);
      setPanel(null);
    } catch (failure) {
      console.warn("falha ao bloquear o jogador:", failure);
      setPanel({ id: message.id, stage: "done", failed: true, text: t("Não foi possível bloquear agora. Tente de novo.") });
    }
  }

  // Cada convite entra na ordem do tempo, antes da primeira mensagem mais nova que ele (ou no fim).
  const invitesAt = new Map<number, ChatInvite[]>();
  for (const invite of [...invites].sort((a, b) => a.session.createdAt - b.session.createdAt)) {
    const index = messages.findIndex((m) => Date.parse(m.timestamp) >= invite.session.createdAt);
    const at = index < 0 ? messages.length : index;
    invitesAt.set(at, [...(invitesAt.get(at) ?? []), invite]);
  }

  return (
    <div ref={feedRef} className="chat-feed" aria-live="polite" aria-busy={status === "loading"} onScroll={onScroll}>
      {status === "loading" && <p className="empty-state">{t("Carregando o chat da sala…")}</p>}
      {status === "error" && <p className="empty-state" role="alert">{t(error ?? "Não foi possível conectar ao chat da sala.")}</p>}
      {status === "ready" && messages.length === 0 && invites.length === 0 && <p className="empty-state">{emptyText ?? t("Nenhuma mensagem ainda. Diga oi para a sala!")}</p>}
      {messages.map((message, index) => <Fragment key={message.id}>
        {(invitesAt.get(index) ?? []).map(renderInvite)}
        {renderMessage(message)}
      </Fragment>)}
      {(invitesAt.get(messages.length) ?? []).map(renderInvite)}
    </div>
  );

  function renderInvite(invite: ChatInvite) {
    return <InviteMessage key={invite.session.id} invite={invite} profiles={profiles} netplay={netplay} />;
  }

  function renderMessage(message: ChatMessage) {
        // Só a resposta gerada neste PC é do RobotX: um jogador chamado "RobotX" não vira bot.
        const bot = Boolean(message.local) && message.author === "RobotX";
        const mine = Boolean(playerId && message.authorId === playerId);
        const authorId = message.authorId;
        // Quem escreveu: o nick do perfil público (mensagens antigas guardavam o nome completo).
        const author = authorId ? nickOf(profiles, authorId) : message.author;
        // Mensagem de quem o jogador bloqueou: só um aviso, com o caminho para desbloquear.
        if (authorId && !mine && blocked.has(authorId)) {
          return (
            <article key={message.id} className="chat-message is-blocked">
              <p className="chat-blocked">
                {t("Mensagem de um jogador que você bloqueou.")}{" "}
                <button type="button" className="chat-link-button" onClick={() => void unblock(authorId).catch((failure) => console.warn("falha ao desbloquear:", failure))}>{t("Desbloquear")}</button>
              </p>
            </article>
          );
        }
        const actionable = Boolean(roomId && playerId && authorId && !mine && !bot && !message.local && !message.pending);
        const open = panel?.id === message.id ? panel : null;
        return (
          <article key={message.id} className={`chat-message ${bot ? "is-bot" : ""} ${mine ? "is-mine" : ""}`} style={message.pending ? { opacity: 0.6 } : undefined}>
            <span className="chat-avatar" aria-hidden="true">{bot ? "RX" : <img className="avatar-img" src={avatarOf(profiles, message.authorId)} alt="" />}</span>
            <div className="chat-body">
              <header>
                <strong>{author}{mine ? ` ${t("(você)")}` : ""}</strong>
                {bot && <small className="chat-tag">{t("BOT")}</small>}
                {bot && <small className="chat-tag is-private">🔒 {t("Reservado para você")}</small>}
                <time dateTime={message.timestamp}>{horario(message.timestamp, locale)}</time>
                {actionable && (
                  <button type="button" className="chat-more" aria-expanded={Boolean(open)} aria-label={t("Denunciar ou bloquear {author}", { author })} title={t("Denunciar ou bloquear")}
                    onClick={() => setPanel(open ? null : { id: message.id, stage: "menu" })}>⋯</button>
                )}
              </header>
              {message.inReplyTo && <blockquote className="chat-reply-to">{message.inReplyTo}</blockquote>}
              {/* Mascara de novo na exibição: mensagens antigas ou de quem burlou o envio. */}
              <p><ChatText text={bot ? message.text : censor(message.text).text} /></p>
              {open && (
                <div className="chat-actions" role="group" aria-label={t("Denunciar ou bloquear")}>
                  {open.stage === "menu" && <>
                    <button type="button" onClick={() => setPanel({ id: message.id, stage: "report" })}>{t("Denunciar mensagem")}</button>
                    <button type="button" onClick={() => setPanel({ id: message.id, stage: "block" })}>{t("Bloquear {author}", { author })}</button>
                    <button type="button" className="is-quiet" onClick={() => setPanel(null)}>{t("Cancelar")}</button>
                  </>}
                  {open.stage === "report" && <>
                    <span className="chat-actions-label">{t("Denunciar por:")}</span>
                    {REPORT_REASONS.map((reason) => <button key={reason.id} type="button" onClick={() => void sendReport(message, reason.id)}>{t(reason.label)}</button>)}
                    <button type="button" className="is-quiet" onClick={() => setPanel(null)}>{t("Cancelar")}</button>
                  </>}
                  {open.stage === "block" && <>
                    <span className="chat-actions-label">{t("Bloquear {author}? Você deixa de ver as mensagens dessa pessoa no chat, no PC e no celular.", { author })}</span>
                    <button type="button" onClick={() => void confirmBlock(message)}>{t("Bloquear")}</button>
                    <button type="button" className="is-quiet" onClick={() => setPanel(null)}>{t("Cancelar")}</button>
                  </>}
                  {open.stage === "busy" && <span className="chat-actions-label">{t("Enviando…")}</span>}
                  {open.stage === "done" && <>
                    <span className={`chat-actions-label ${open.failed ? "is-error" : ""}`} role="status">{open.text}</span>
                    <button type="button" className="is-quiet" onClick={() => setPanel(null)}>{t("Fechar")}</button>
                  </>}
                </div>
              )}
            </div>
          </article>
        );
  }
}

/** Label of an answered invite. */
const OUTCOME_LABEL: Record<Exclude<InviteOutcome, "pending">, string> = { accepted: "Aceito", declined: "Recusado", canceled: "Cancelado", closed: "Encerrado" };

/**
 * A netplay invite as a message of whoever sent it, seen only by the two players: the sender can
 * cancel it while it waits, the invited one accepts or declines it, and the answer stays marked.
 */
function InviteMessage({ invite: { session, sent, outcome }, profiles, netplay }: {
  invite: ChatInvite;
  profiles: ReturnType<typeof usePublicProfiles>;
  netplay: NetplayInvites;
}) {
  const { t, locale } = useI18n();
  const host = nickOf(profiles, session.hostUid);
  const guest = nickOf(profiles, session.guestUid);
  const when = new Date(session.createdAt).toISOString();
  const title = sent
    ? t("Você convidou {name} para jogar {game} em dupla", { name: guest, game: session.title })
    : t("{name} convidou você para jogar {game} em dupla", { name: host, game: session.title });
  const text = outcome === "pending"
    ? sent ? t("Esperando {name} aceitar.", { name: guest })
      : netplay.busy ? t("Você está em outra partida. O convite continua aqui até você terminar.") : t("Treino online: não vale ranking nem gasta ficha. Você é o jogador 2.")
    : outcome === "accepted" ? sent ? t("{name} aceitou o convite.", { name: guest }) : t("Você aceitou o convite.")
    : outcome === "declined" ? sent ? t("{name} recusou o convite.", { name: guest }) : t("Você recusou o convite.")
    : outcome === "canceled" ? sent ? t("Você cancelou o convite.") : t("{name} cancelou o convite.", { name: host })
    : t("Este convite não vale mais.");
  return (
    <article className={`chat-message is-invite ${sent ? "is-mine" : ""}`} aria-labelledby={`chat-invite-${session.id}`}>
      <span className="chat-avatar" aria-hidden="true"><img className="avatar-img" src={avatarOf(profiles, session.hostUid)} alt="" /></span>
      <div className="chat-body">
        <header>
          <strong>{host}{sent ? ` ${t("(você)")}` : ""}</strong>
          <small className="chat-tag is-private">🔒 {t("Só vocês dois veem")}</small>
          <time dateTime={when}>{horario(when, locale)}</time>
        </header>
        <div className={`chat-invite is-${outcome}`}>
          <p id={`chat-invite-${session.id}`} className="chat-invite-title">{title}</p>
          <p className="chat-invite-text">{text}</p>
          {outcome !== "pending"
            ? <span className="chat-invite-status" role="status">{outcome === "accepted" ? "✓ " : ""}{t(OUTCOME_LABEL[outcome])}</span>
            : <div className="netplay-chat-card-actions">
                {sent
                  ? <button type="button" className="netplay-chat-decline" onClick={() => netplay.cancel(session)}>{t("Cancelar convite")}</button>
                  : <>
                      <button type="button" className="netplay-chat-decline" onClick={() => netplay.decline(session)}>{t("Recusar")}</button>
                      <button type="button" className="netplay-chat-accept" onClick={() => netplay.accept(session)} disabled={netplay.busy} title={netplay.busy ? t("Termine a partida atual para aceitar") : undefined}>{t("Aceitar e jogar")}</button>
                    </>}
              </div>}
        </div>
      </div>
    </article>
  );
}
