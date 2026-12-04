import { useEffect, useRef } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useI18n } from "../i18n";
import { censor } from "./profanity";
import { useMyModeration } from "./useModeration";
import { MUTED_MESSAGE } from "./useRoomChat";
import { readEmulatorControls } from "./emulatorControls";
import { MAX_NETPLAY_MESSAGE, sendNetplayMessage, watchPartnerMessages } from "./netplayChat";

/** How long the microphone stays open for a voice message. */
const VOICE_SECONDS = 10;

interface OverlayEvent {
  pid: number;
  kind: "chat" | "voice" | "open_settings" | "display";
  text: string | null;
}

export interface NetplayChatMatch {
  myUid: string;
  /** Session of the match in progress, once its game is connecting. */
  sessionId: string | null;
  partnerUid: string | null;
  partnerName: string | null;
  /** Engine process of the match. */
  pid: number | null;
  playing: boolean;
}

/** Player-facing text of a voice message that did not go through (Rust `voice`). */
function voiceFailure(error: unknown): string | null {
  const code = String(error);
  if (code.includes("VOICE_BUSY")) return null;
  if (code.includes("VOICE_NO_MICROPHONE")) return "Não encontramos um microfone. Ligue o microfone e tente de novo.";
  if (code.includes("VOICE_SILENT")) return "Não ouvimos nada. Aperte o botão e fale em seguida.";
  if (code.includes("VOICE_NOT_UNDERSTOOD")) return "Não deu para entender a fala. Tente de novo.";
  return "A mensagem de voz não funcionou agora. Escreva com o Espaço.";
}

/**
 * The online co-op chat, typed or spoken inside the game: sends what the ShmupX Emulator reports to
 * the partner and shows the partner's messages over the game.
 */
export function useNetplayChat(match: NetplayChatMatch) {
  const { t, locale } = useI18n();
  const moderation = useMyModeration(match.myUid);
  const state = useRef({ match, t, locale, moderation });
  state.current = { match, t, locale, moderation };

  const note = (pid: number, text: string) => {
    invoke("engine_chat_note", { pid, text: state.current.t(text) }).catch((error) => console.warn("netplay chat: note not shown:", error));
  };
  const show = (pid: number, own: boolean, name: string, text: string) => {
    invoke("engine_chat_message", { pid, own, name, text }).catch((error) => console.warn("netplay chat: message not shown:", error));
  };

  /** Sends a message of this player in the match of engine `pid`. */
  async function deliver(pid: number, raw: string) {
    const { match: current, moderation: mine } = state.current;
    if (current.pid !== pid || !current.sessionId) return note(pid, "A dupla terminou: não há para quem enviar.");
    if (mine.muted || mine.banned || mine.disabled || mine.chatHidden) return note(pid, MUTED_MESSAGE);
    const text = censor(raw.trim().slice(0, MAX_NETPLAY_MESSAGE)).text;
    if (!text) return;
    show(pid, true, state.current.t("Você"), text);
    try {
      await sendNetplayMessage(current.sessionId, current.myUid, text);
    } catch (error) {
      console.warn("netplay chat: not sent:", error);
      note(pid, "A mensagem não foi enviada. Tente de novo.");
    }
  }

  async function voice(pid: number) {
    const { match: current, locale: language } = state.current;
    if (current.pid !== pid || !current.sessionId) return note(pid, "A dupla terminou: não há para quem enviar.");
    const closeMicrophone = () => invoke("engine_chat_voice", { pid, seconds: 0 }).catch(() => undefined);
    await invoke("engine_chat_voice", { pid, seconds: VOICE_SECONDS }).catch(() => undefined);
    try {
      const text = await invoke<string>("voice_message", { seconds: VOICE_SECONDS, language });
      await closeMicrophone();
      await deliver(pid, text);
    } catch (error) {
      console.warn("netplay chat: voice message failed:", error);
      const message = voiceFailure(error);
      if (message === null) return;
      await closeMicrophone();
      note(pid, message);
    }
  }

  const actions = useRef({ deliver, voice });
  actions.current = { deliver, voice };

  // What the player does inside the game.
  useEffect(() => {
    if (!isTauri()) return;
    const stop = listen<OverlayEvent>("engine://overlay", ({ payload }) => {
      if (payload.kind === "chat" && payload.text) void actions.current.deliver(payload.pid, payload.text);
      else if (payload.kind === "voice") void actions.current.voice(payload.pid);
    });
    return () => { void stop.then((unlisten) => unlisten()); };
  }, []);

  // The match is running: the chat gets its texts and buttons, once per game.
  const prepared = useRef<number | null>(null);
  useEffect(() => {
    const pid = match.pid;
    if (!isTauri() || pid === null || !match.playing || prepared.current === pid) return;
    prepared.current = pid;
    const translate = state.current.t;
    void invoke("engine_chat_labels", { pid, hint: translate("Enter: enviar   Esc: cancelar"), listening: translate("Gravando a sua voz… {s}") })
      .then(() => invoke("engine_apply_controls", { controls: readEmulatorControls() }))
      .then(() => invoke("engine_chat_note", { pid, text: translate("Aperte Espaço para conversar com {name}.", { name: state.current.match.partnerName ?? "" }) }))
      .catch((error) => console.warn("netplay chat: not prepared:", error));
  }, [match.pid, match.playing]);

  // What the partner writes, over the game.
  useEffect(() => {
    const { sessionId, partnerUid, pid } = match;
    if (!isTauri() || !sessionId || !partnerUid || pid === null) return;
    return watchPartnerMessages(sessionId, partnerUid, (text) => {
      show(pid, false, state.current.match.partnerName ?? "", censor(text.slice(0, MAX_NETPLAY_MESSAGE)).text);
    });
  }, [match.sessionId, match.partnerUid, match.pid]);
}
