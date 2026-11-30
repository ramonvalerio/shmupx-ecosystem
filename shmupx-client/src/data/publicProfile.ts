import { useCallback, useEffect, useState } from "react";
import { doc, onSnapshot } from "firebase/firestore";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { db } from "../auth/firebase";
import { errorMessage } from "./errorMessage";

/** Perfil público do próprio jogador (backend `GET /api/me/profile`). */
export interface MyPublicProfile {
  handle: string;
  /** Já usou a troca livre do nick: outra só pelo suporte. */
  handle_locked: boolean;
  handle_request: { status: string; requested: string } | null;
  avatar: string | null;
}

export const DEFAULT_AVATAR = "/img/avatar-default.png";
const EVENT = "shmupx:my-public-profile";
const RETRY_MS = 3_000;
const MAX_RETRY_MS = 60_000;

/** O último perfil público lido (nick e avatar), para quem não é tela (o cartão do Caravan). */
let latest: MyPublicProfile | null = null;
if (typeof window !== "undefined") window.addEventListener(EVENT, (event) => { latest = (event as CustomEvent<MyPublicProfile>).detail; });
export function readMyPublicProfile(): MyPublicProfile | null {
  return latest;
}

/** Meu perfil público; `refresh` relê do backend e avisa todas as telas. */
export function useMyPublicProfile(displayName: string) {
  const [profile, setProfile] = useState<MyPublicProfile | null>(latest);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    if (!isTauri()) return true;
    try {
      const value = await invoke<MyPublicProfile>("perfil_obter", { nome: displayName });
      window.dispatchEvent(new CustomEvent(EVENT, { detail: value }));
      setError(null);
      return true;
    } catch (failure) {
      setError(errorMessage(failure));
      return false;
    }
  }, [displayName]);

  useEffect(() => {
    const onChange = (event: Event) => setProfile((event as CustomEvent<MyPublicProfile>).detail);
    window.addEventListener(EVENT, onChange);
    let stopped = false;
    let timer: number | undefined;
    let delay = RETRY_MS;
    const attempt = async () => {
      if ((await refresh()) || stopped) return;
      timer = window.setTimeout(() => void attempt(), delay);
      delay = Math.min(delay * 2, MAX_RETRY_MS);
    };
    void attempt();
    return () => { stopped = true; window.clearTimeout(timer); window.removeEventListener(EVENT, onChange); };
  }, [refresh]);

  /** Depois de trocar nick/avatar: o backend devolve o perfil (ou relemos). */
  const apply = useCallback((value: MyPublicProfile) => window.dispatchEvent(new CustomEvent(EVENT, { detail: value })), []);
  return { profile, error, refresh, apply };
}

/** Avatar e nick de outros jogadores (`publicProfiles/{uid}`), com cache compartilhado. */
interface PublicInfo { avatar?: string; handle?: string }
const cache = new Map<string, PublicInfo>();
const subscriptions = new Map<string, { count: number; stop: () => void }>();
const CHANGED = "shmupx:public-profiles";

function subscribe(uid: string) {
  const current = subscriptions.get(uid);
  if (current) { current.count += 1; return; }
  const stop = onSnapshot(
    doc(db, "publicProfiles", uid),
    (snapshot) => {
      const data = snapshot.data() ?? {};
      cache.set(uid, {
        avatar: typeof data.avatar === "string" && data.avatar.startsWith("data:image/") ? data.avatar : undefined,
        handle: typeof data.handle === "string" ? data.handle : undefined,
      });
      window.dispatchEvent(new CustomEvent(CHANGED, { detail: uid }));
    },
    (error) => {
      console.warn(`perfil público de ${uid}: falha ao ouvir:`, error);
      if (subscriptions.get(uid)?.stop === stop) subscriptions.delete(uid);
    },
  );
  subscriptions.set(uid, { count: 1, stop });
}

function unsubscribe(uid: string) {
  const current = subscriptions.get(uid);
  if (!current) return;
  current.count -= 1;
  if (current.count <= 0) { current.stop(); subscriptions.delete(uid); }
}

/** `uid -> { avatar, handle }` dos jogadores pedidos, atualizado em tempo real. */
export function usePublicProfiles(uids: string[]): Map<string, PublicInfo> {
  const key = [...new Set(uids.filter(Boolean))].sort().join(",");
  const [, setVersion] = useState(0);
  useEffect(() => {
    const ids = key ? key.split(",") : [];
    ids.forEach(subscribe);
    const watched = new Set(ids);
    const onChange = (event: Event) => { if (watched.has((event as CustomEvent<string>).detail)) setVersion((v) => v + 1); };
    window.addEventListener(CHANGED, onChange);
    return () => { window.removeEventListener(CHANGED, onChange); ids.forEach(unsubscribe); };
  }, [key]);
  return cache;
}

/**
 * Nome público de um jogador: só o nick (`publicProfiles/{uid}.handle`). O nome completo da conta é
 * para avisos e e-mail, nunca para os outros jogadores verem. Sem nick ainda: "Jogador".
 */
export function nickOf(profiles: Map<string, PublicInfo>, uid: string | undefined): string {
  return (uid && profiles.get(uid)?.handle) || "Jogador";
}

export function useMyHandle(uid: string): string | null {
  return usePublicProfiles([uid]).get(uid)?.handle ?? null;
}

/** Avatar de um jogador (ou o padrão). */
export function avatarOf(profiles: Map<string, PublicInfo>, uid: string | undefined): string {
  return (uid && profiles.get(uid)?.avatar) || DEFAULT_AVATAR;
}
