import { useEffect, useSyncExternalStore } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";

/**
 * "Gravar gameplay": a mesma opção na sala (ao lado da Live no YouTube) e em Configurações ›
 * Armazenamento. Fica no Rust (`capture::destino`, desmarcada por padrão); aqui só o espelho para as
 * telas mudarem juntas. Com a live ligada a partida não grava (a live fica no YouTube).
 */
/**
 * Gravar gameplay ainda não está disponível (Coming soon): o interruptor da sala e a opção de
 * Configurações › Armazenamento ficam desligados e sem como ligar, e quem já tinha ligado volta a
 * desligado ao abrir o Client. Os jogos validados pelo vídeo continuam gravando só para a validação.
 */
export const RECORD_GAMEPLAY_SOON = true;

let value: boolean | null = null;
let loading: Promise<void> | null = null;
let version = 0;
const listeners = new Set<() => void>();
const subscribeListeners = (listener: () => void) => { listeners.add(listener); return () => { listeners.delete(listener); }; };

function notify(next: boolean) {
  version += 1;
  value = next;
  listeners.forEach((listener) => listener());
}

function load() {
  if (!isTauri()) return;
  const started = version;
  loading ??= invoke<{ gravar: boolean }>("gravacoes_destino")
    .then(async (destino) => {
      // Em breve: quem tinha ligado volta a desligado (nada fica gravado sem o jogador ver a opção).
      if (RECORD_GAMEPLAY_SOON && destino.gravar) destino = await invoke<{ gravar: boolean }>("gravacoes_definir_gravar", { gravar: false });
      if (version === started) notify(destino.gravar);
    })
    .catch((error) => console.warn("gravar gameplay: falha ao ler a opção:", error))
    .finally(() => { loading = null; });
}

/** Liga ou desliga "Gravar gameplay"; devolve o destino atualizado (o que o Rust gravou). */
export async function setRecordGameplay<T extends { gravar: boolean }>(on: boolean): Promise<T> {
  const destino = await invoke<T>("gravacoes_definir_gravar", { gravar: on && !RECORD_GAMEPLAY_SOON });
  notify(destino.gravar);
  return destino;
}

/** `null` enquanto carrega (ou fora do app). */
export function useRecordGameplay(): boolean | null {
  const current = useSyncExternalStore(subscribeListeners, () => value);
  useEffect(() => { if (value === null) load(); }, []);
  return current;
}
