import { useCallback, useEffect, useRef, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { GamepadNavigationInput, isGameCard, moveBetweenCards, moveFocus, pressCoin, visibleControls, visibleDialog, type Direction } from "./navigationInput";
import { readMappings, mappedPad, MAPPINGS_EVENT } from "./controllerMappings";

/**
 * Big Picture: para uma estação de jogos dedicada. Ele é uma configuração que vale ao abrir o
 * Client (Configurações › Abrir em modo Big Picture), lida uma vez: `enabled` não muda durante a
 * sessão. Desligado (o padrão), nada dele roda: sem atalho Alt+Enter e sem ler o controle a cada
 * quadro. Ligado, o Client abre em Big Picture; Esc sai e Alt+Enter volta, e o controle navega a tela.
 */
export function useBigPicture(enabled: boolean) {
  const rootRef = useRef<HTMLElement>(null);
  const previousFocus = useRef<HTMLElement | null>(null);
  const switching = useRef(false);
  const requestedStartup = useRef(enabled);
  const [active, setActive] = useState(false);
  const [error, setError] = useState("");
  const [controller, setController] = useState("Controle não detectado");
  const [mappings,setMappings] = useState(readMappings);
  useEffect(()=>{
    if (!enabled) return;
    const refresh=()=>setMappings(readMappings());
    window.addEventListener(MAPPINGS_EVENT,refresh);
    window.addEventListener("storage",refresh);
    return ()=>{window.removeEventListener(MAPPINGS_EVENT,refresh);window.removeEventListener("storage",refresh);};
  },[enabled]);

  const changeMode = useCallback(async (next: boolean) => {
    if (switching.current) return;
    switching.current = true;
    setError("");
    if (next) previousFocus.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    try {
      if (isTauri()) await getCurrentWindow().setFullscreen(next);
      setActive(next);
      requestAnimationFrame(() => {
        if (!next) { previousFocus.current?.focus(); return; }
        // Entra no Big Picture com o foco no jogo selecionado (ou na sala aberta) para o controle já andar dali.
        const root = rootRef.current;
        const target = root?.querySelector<HTMLElement>('.game-grid .game-card[aria-pressed="true"]')
          ?? root?.querySelector<HTMLElement>(".navigation-tabs button[aria-current]")
          ?? root?.querySelector<HTMLElement>(".game-grid .game-card");
        target?.focus();
      });
    } catch { setError("Não foi possível alterar o modo de tela. Tente novamente."); }
    finally { switching.current = false; }
  }, []);

  useEffect(() => {
    if (requestedStartup.current) { requestedStartup.current = false; void changeMode(true); }
  }, [changeMode]);

  useEffect(() => {
    if (!enabled) return;
    // Alt+Enter liga/desliga o Big Picture. Na captura, antes de tudo: o Enter não chega ao botão ou
    // card com foco (que abriria a sala), e segurar as teclas não fica alternando.
    function handleShortcut(event: KeyboardEvent) {
      if (!event.altKey || event.key !== "Enter") return;
      event.preventDefault();
      event.stopPropagation();
      if (!event.repeat) void changeMode(!active);
    }
    window.addEventListener("keydown", handleShortcut, { capture: true });
    return () => window.removeEventListener("keydown", handleShortcut, { capture: true });
  }, [active, changeMode, enabled]);

  useEffect(() => {
    function handleKey(event: KeyboardEvent) {
      // Setas já tratadas (ex.: andar entre os cards da Coleção) não movem o foco de novo.
      if (!active || event.defaultPrevented) return;
      // A modal owns its focus while open; the shell must not steal arrow keys or Escape.
      if (visibleDialog()) return;
      if (event.key === "Escape") { event.preventDefault(); void changeMode(false); return; }
      if (!["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"].includes(event.key)) return;
      const current = document.activeElement;
      if (!(current instanceof HTMLElement) || !rootRef.current?.contains(current)) return;
      if (current.matches("input,select,textarea,[contenteditable=true]")) return;
      if (moveFocus(rootRef.current, event.key.slice(5).toLowerCase() as Direction)) event.preventDefault();
    }
    window.addEventListener("keydown", handleKey);
    return () => window.removeEventListener("keydown", handleKey);
  }, [active, changeMode]);

  // Com o Big Picture ligado nas Configurações, o controle navega o Client (também depois de sair do
  // modo com Esc): o direcional anda entre os cards da Coleção, o A abre a sala do card e o START
  // clica na ficha (Play Ranked). Com o jogo em primeiro plano (o Client sem foco), nada é lido.
  useEffect(() => {
    if (!enabled) return;
    const input = new GamepadNavigationInput();
    let frame = 0;
    let padIdentity = "";
    // O texto do rodapé só muda quando a situação do controle muda (não a cada quadro).
    let shown = "";
    const show = (text: string) => { if (text !== shown) { shown = text; setController(text); } };
    function poll(now: number) {
      frame = requestAnimationFrame(poll);
      if (!document.hasFocus() || document.hidden) { input.reset(); return; }
      let pads: (Gamepad | null)[];
      try { pads = navigator.getGamepads ? [...navigator.getGamepads()] : []; }
      catch { show("Controle indisponível neste ambiente"); input.reset(); return; }
      const pad = pads.find((candidate) => candidate?.connected && (candidate.mapping === "standard" || mappings.some((mapping)=>mapping.deviceId===candidate.id)));
      if (!pad) { show("Controle não detectado · use o teclado"); padIdentity = ""; input.reset(); return; }
      const identity = `${pad.index}:${pad.id}`;
      if (identity !== padIdentity) { padIdentity = identity; input.reset(); }
      show("Controle conectado · direcional / A confirmar / B voltar");
      const dialog = visibleDialog();
      const scope = dialog ?? rootRef.current;
      if (scope?.dataset.capturingController === "true") { input.reset(); return; }
      const mapping=mappings.find((profile)=>profile.deviceId===pad.id);
      const action = input.read(mapping ? mappedPad(pad,mapping) : pad, now);
      if (!action || !scope) return;
      if (action === "start") { pressCoin(); return; }
      const card = document.activeElement;
      // A no card: abre a sala do jogo, como o Enter (o card já foi selecionado ao receber o foco).
      const openCard = () => { if (!dialog && isGameCard(card)) { card.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })); return true; } return false; };
      if (!active) {
        if (action === "confirm") openCard();
        else if (action !== "back") moveBetweenCards(action);
        return;
      }
      if (action === "back") {
        const dialog = visibleDialog();
        if (dialog) dialog.querySelector<HTMLButtonElement>("[data-dialog-close]")?.click();
        else {
          const profileMenu = rootRef.current?.querySelector<HTMLElement>("#profile-actions");
          // O menu do perfil não tem mais botão "Fechar": o "voltar" do controle manda um Esc.
          if (profileMenu) profileMenu.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
          else void changeMode(false);
        }
        return;
      }
      const focused = document.activeElement;
      if (!(focused instanceof HTMLElement) || !scope.contains(focused) || focused.getClientRects().length === 0) { visibleControls(scope)[0]?.focus(); return; }
      if (action === "confirm") {
        if (!openCard() && focused.matches("button:not(:disabled),input[type=checkbox],input[type=radio],a[href]")) focused.click();
      } else if (focused instanceof HTMLSelectElement && (action === "left" || action === "right")) {
        const next = Math.max(0, Math.min(focused.options.length - 1, focused.selectedIndex + (action === "left" ? -1 : 1)));
        if (next !== focused.selectedIndex && !focused.options[next]?.disabled) { focused.selectedIndex = next; focused.dispatchEvent(new Event("change", { bubbles: true })); }
      } else if (!(isGameCard(focused) && moveBetweenCards(action))) moveFocus(scope, action);
    }
    frame = requestAnimationFrame(poll);
    return () => cancelAnimationFrame(frame);
  }, [active, changeMode, mappings, enabled]);

  return { rootRef, active, error, controller, toggle: () => { if (enabled) void changeMode(!active); } };
}
