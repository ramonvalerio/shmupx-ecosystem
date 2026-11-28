import { createContext, useContext, useLayoutEffect, useRef, useState, useSyncExternalStore } from "react";
import { createPortal } from "react-dom";
import type { GameRoom } from "../types/room";
import { ArcadeCabinet } from "./ArcadeCabinet";

/**
 * Um gabinete só para o Client inteiro. Minhas coleções e cada sala aberta deixam um encaixe
 * (`CabinetSlot`) e o mesmo gabinete (`CabinetHost`, montado uma vez no shell) vai para o encaixe da
 * tela que está à mostra, com o jogo dela. As telas escondidas (salas em outras abas) ficam sem
 * gabinete: nada de ler o controle, animar a alavanca ou carregar o trailer por elas.
 *
 * O gabinete é desenhado num `div` próprio (portal) que muda de lugar no DOM: trocar de tela move o
 * mesmo gabinete, sem montar outro.
 */
export interface SharedCabinetProps {
  room: GameRoom;
  className?: string;
  video?: boolean;
  controls?: boolean;
}

interface Claim {
  token: symbol;
  el: HTMLElement;
  props: SharedCabinetProps;
}

/** Encaixes à mostra; o último a aparecer fica com o gabinete. */
let claims: Claim[] = [];
let current: Claim | null = null;
const listeners = new Set<() => void>();

function emit() {
  current = claims[claims.length - 1] ?? null;
  for (const listener of listeners) listener();
}

function claim(token: symbol, el: HTMLElement, props: SharedCabinetProps) {
  claims = [...claims.filter((c) => c.token !== token), { token, el, props }];
  emit();
}

function updateClaim(token: symbol, props: SharedCabinetProps) {
  const index = claims.findIndex((c) => c.token === token);
  if (index < 0) return;
  claims = claims.map((c, i) => (i === index ? { ...c, props } : c));
  if (index === claims.length - 1) emit();
}

function release(token: symbol) {
  if (!claims.some((c) => c.token === token)) return;
  claims = claims.filter((c) => c.token !== token);
  emit();
}

const subscribe = (listener: () => void) => { listeners.add(listener); return () => { listeners.delete(listener); }; };

/**
 * A tela (Minhas coleções, uma sala, o Ranking…) está à mostra? O shell avisa; as telas escondidas
 * não pegam o gabinete e param o que só faz sentido na tela.
 */
export const StageVisible = createContext(true);
export const useStageVisible = () => useContext(StageVisible);

/** Lugar do gabinete numa tela. `slotClassName`: o tamanho do gabinete ali. */
export function CabinetSlot({ slotClassName = "", ...props }: SharedCabinetProps & { slotClassName?: string }) {
  const visible = useStageVisible();
  const ref = useRef<HTMLDivElement>(null);
  const [token] = useState(() => Symbol("cabinet-slot"));
  const propsRef = useRef(props);
  propsRef.current = props;
  // Antes de pintar: a tela aparece já com o gabinete, sem um quadro vazio.
  useLayoutEffect(() => {
    if (!visible || !ref.current) return;
    claim(token, ref.current, propsRef.current);
    return () => release(token);
  }, [visible, token]);
  useLayoutEffect(() => {
    updateClaim(token, { room: props.room, className: props.className, video: props.video, controls: props.controls });
  }, [token, props.room, props.className, props.video, props.controls]);
  return <div ref={ref} className={`cabinet-slot ${slotClassName}`} />;
}

/** O gabinete compartilhado: montado uma vez (no shell), desenhado no encaixe da tela à mostra. */
export function CabinetHost() {
  const active = useSyncExternalStore(subscribe, () => current);
  const [container] = useState(() => {
    const div = document.createElement("div");
    div.className = "cabinet-host";
    return div;
  });
  // Os últimos dados: sem encaixe à mostra, o gabinete fica guardado (fora da tela, parado) com eles,
  // e volta sem recarregar a arte ao reaparecer.
  const [last, setLast] = useState<SharedCabinetProps | null>(null);
  const props = active?.props ?? last;
  useLayoutEffect(() => { if (active) setLast(active.props); }, [active]);
  useLayoutEffect(() => {
    if (active) { if (container.parentElement !== active.el) active.el.appendChild(container); }
    else container.remove();
  }, [active?.el, container]); // eslint-disable-line react-hooks/exhaustive-deps
  useLayoutEffect(() => () => container.remove(), [container]);
  if (!props) return null;
  return createPortal(<ArcadeCabinet {...props} active={active !== null} />, container);
}
