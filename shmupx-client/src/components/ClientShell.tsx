import { useI18n } from "../i18n";
import { Fragment, memo, useEffect, useRef, useState, type ReactNode, type CSSProperties } from "react";
import { getVersion } from "@tauri-apps/api/app";
import { invoke, isTauri } from "@tauri-apps/api/core";
import type { GameRoom } from "../types/room";
import { EventsPage, HelpPage, HomePage, isSection, RankingPage, type Section } from "./ClientPages";
import { saveScreen, screenToRestore } from "../data/estadoLocal";
import { SubmissionsPage, SubscriptionPage } from "./AccountPages";
import { useBigPicture } from "./useBigPicture";
import type { SessionRun } from "../types/submission";
import CollectionPane from "./CollectionPane";
import RoomRankingView from "./RoomRankingView";
import { useDragReorder } from "./useDragReorder";
import SettingsPage from "./SettingsPage";
import { readPreferences, PREFERENCES_KEY } from "./settingsState";
import NotificationBell from "./NotificationBell";
import NotificationPage from "./NotificationPage";
import { useNotifications } from "../data/useNotifications";
import { useAutoUpdate } from "../data/useAutoUpdate";
import { useInterfaceUpdate } from "../data/useInterfaceUpdate";
import { liveActive, useCountdown, useLive } from "../data/useLive";
import { AMBIENTE, type PlayerProfile } from "../auth/firebase";
import { leaveRoomPresence, usePresenceHeartbeat, videoIdFromUrl } from "../data/useRoomPresence";
import { useAccountPlaying } from "../data/playing";
import { clearRoomSession, roomJoinedAt } from "../data/roomSession";
import { useDialogFocus } from "./useDialogFocus";
import { DEFAULT_AVATAR, useMyPublicProfile } from "../data/publicProfile";
import { savePresenceMode, usePresenceMode } from "../data/presenceMode";
import PlayerStatus from "./PlayerStatus";
import { visibleDialog } from "./navigationInput";
import { usePlayersPanel } from "../data/playersPanel";
import FirstRunTutorial, { useFirstRunTutorial, type TutorialTopic } from "./FirstRunTutorial";
import HowToUseDialog from "./HowToUseDialog";
import GameControlButton from "./GameControlButton";
import LibrarySyncStatus from "./LibrarySyncStatus";
import DialogClose from "./DialogClose";
import RoomLimitDialog from "./RoomLimitDialog";
import { isSupported } from "../data/validation";
import { CabinetHost, StageVisible } from "./cabinetShare";

/** Salas abertas nas abas, por jogador: fechar o app não tira o jogador da sala. */
const openRoomsKey = (uid: string) => `shmupx.client.openRooms.v1.${uid}`;
/** Salas abertas ao mesmo tempo (abas e menu lateral). */
const MAX_OPEN_ROOMS = 5;
/** Alvos do tutorial no menu do topo: Minhas coleções, o jogo (sala) e o Ranking dele. */
const CRUMB_TARGETS = ["crumb-collection", "crumb-room", "crumb-ranking"];
/** The room's Events tab is not open to players yet: its crumb shows as "coming soon" and does nothing. */
const EVENTS_TAB_RELEASED = false;

/**
 * Uma tela do palco (Coleção, sala, Ranking, Eventos), que fica montada ao trocar de aba. Escondida,
 * ela não re-renderiza com o resto do Client (só com os próprios dados, como o chat que chega) e
 * volta atualizada ao aparecer. `shown`: a área da Coleção está na tela (não Configurações etc.).
 */
const StageView = memo(function StageView({ hidden, shown, children }: { hidden: boolean; shown: boolean; children: ReactNode }) {
  return (
    <div className="room-stage-view" hidden={hidden}>
      <StageVisible.Provider value={shown && !hidden}>{children}</StageVisible.Provider>
    </div>
  );
}, (prev, next) => prev.hidden && next.hidden);

function readOpenRooms(uid: string): string[] {
  try {
    const value = JSON.parse(localStorage.getItem(openRoomsKey(uid)) ?? "[]");
    return Array.isArray(value) ? value.filter((id): id is string => typeof id === "string").slice(0, MAX_OPEN_ROOMS) : [];
  } catch {
    return [];
  }
}

interface ClientShellProps {
  rooms: GameRoom[];
  selectedRoomId: string | null;
  recordingRoomId: string | null;
  onSelectRoom: (id: string) => void;
  /** Conteúdo da sala de um jogo; `openRanking` troca a aba para o ranking do jogo. */
  renderRoom: (room: GameRoom, actions: { openRanking: () => void; showCollection: () => void }) => ReactNode;
  runs: SessionRun[];
  profile: PlayerProfile;
  onProfile: (profile: PlayerProfile) => void;
  onSignOut: () => void;
  /** Jogos abertos em treino neste PC (id do jogo -> pid), para o STOP do indicador global. */
  practiceGames?: Record<string, number>;
}

export default function ClientShell({ rooms, selectedRoomId, recordingRoomId, onSelectRoom, renderRoom, runs, profile, onProfile, onSignOut, practiceGames = {} }: ClientShellProps) {
  const { t, setLanguage } = useI18n();
  const [preferences, setPreferences] = useState(readPreferences);
  // Paleta também na raiz: janelas e o tutorial, abertos fora da área principal, seguem o tema.
  useEffect(() => {
    document.documentElement.dataset.theme = preferences.appearance;
    return () => { delete document.documentElement.dataset.theme; };
  }, [preferences.appearance]);
  // O app abre na Coleção (a tela principal); logo depois de uma atualização, na tela em que estava
  // (estadoLocal). Uma seção que não existe mais volta para Minhas coleções.
  const restored = screenToRestore(profile.uid);
  const [section, setSection] = useState<Section>(() => (restored && isSection(restored.section) ? restored.section : "collection"));
  const [storageError, setStorageError] = useState(false);
  const [profileMenuOpen, setProfileMenuOpen] = useState(false);
  // Configurações numa janela (engrenagem acima do avatar); o avatar só tem status e sair.
  const [settingsOpen, setSettingsOpen] = useState(() => restored?.settingsOpen ?? false);
  /** HOW TO USE aberto: o jogador escolhe a dúvida antes do tutorial. */
  const [howToOpen, setHowToOpen] = useState(false);
  const settingsDialogRef = useDialogFocus(settingsOpen, () => setSettingsOpen(false));
  const presenceMode = usePresenceMode();
  const myPublic = useMyPublicProfile(profile.displayName);
  const profileMenuRef = useRef<HTMLDivElement>(null);
  const profileButtonRef = useRef<HTMLButtonElement>(null);
  // O menu do perfil fecha com um clique fora dele (o botão do avatar alterna sozinho).
  useEffect(() => {
    if (!profileMenuOpen) return;
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node;
      if (profileMenuRef.current?.contains(target) || profileButtonRef.current?.contains(target)) return;
      setProfileMenuOpen(false);
    };
    window.addEventListener("pointerdown", onPointerDown, true);
    return () => window.removeEventListener("pointerdown", onPointerDown, true);
  }, [profileMenuOpen]);
  // Big Picture: vale como estava nas Configurações ao abrir o Client (mudar lá vale ao reabrir).
  const [bigPictureEnabled] = useState(preferences.startupBigPicture);
  const bigPicture = useBigPicture(bigPictureEnabled);
  const recordingRoom = rooms.find((room) => room.id === recordingRoomId);
  const notifications = useNotifications();
  const live = useLive();
  const liveCountdown = useCountdown(live.state.status === "live" ? live.state.ends_at_ms : null);
  const liveRoom = rooms.find((room) => room.id === live.state.game_id);
  // Instalar fecha o app (e troca o motor): nunca com uma gravação, um jogo aberto ou uma live.
  const updateBusy = Boolean(recordingRoom) || Object.keys(practiceGames).length > 0 || liveActive(live.state);
  const autoUpdate = useAutoUpdate(updateBusy);
  // Interface nova sem instalador: um recarregar rápido (a atualização do programa, se houver, vem antes).
  const interfaceUpdate = useInterfaceUpdate(updateBusy || autoUpdate.state.status !== "idle");
  const autoUpdateActive = autoUpdate.state.status !== "idle" && autoUpdate.state.status !== "error";
  const [notificationId, setNotificationId] = useState<string | null>(() => restored?.notificationId ?? null);
  function openNotification(id: string | null) { setNotificationId(id); setSection("notification"); }

  useEffect(() => {
    try { localStorage.setItem(PREFERENCES_KEY, JSON.stringify(preferences)); setStorageError(false); }
    catch { setStorageError(true); }
  }, [preferences]);

  // Salas abertas em abas; `activeRoomId` null mostra a grade da coleção.
  const [openRoomIds, setOpenRoomIds] = useState<string[]>(() => readOpenRooms(profile.uid));
  const [activeRoomId, setActiveRoomId] = useState<string | null>(() => restored?.activeRoomId ?? null);
  const [rankingRoomIds, setRankingRoomIds] = useState<string[]>(() => restored?.rankingRoomIds ?? []);
  // Eventos do jogo: a aba depois do Ranking (uma das duas por sala; abrir uma fecha a outra).
  const [eventsRoomIds, setEventsRoomIds] = useState<string[]>(() => restored?.eventsRoomIds ?? []);
  const activeRoom = rooms.find((room) => room.id === activeRoomId) ?? null;
  // Menu lateral = os jogos abertos, na mesma ordem das abas; arrastar ali reordena as abas também.
  const railDrag = useDragReorder({ ids: openRoomIds, onReorder: setOpenRoomIds, axis: "y" });

  useEffect(() => {
    try { localStorage.setItem(openRoomsKey(profile.uid), JSON.stringify(openRoomIds)); } catch { /* fica só nesta sessão */ }
  }, [profile.uid, openRoomIds]);
  // Depois de uma atualização: o jogo que estava selecionado volta selecionado.
  useEffect(() => {
    if (restored?.selectedRoomId) onSelectRoom(restored.selectedRoomId);
  }, []); // eslint-disable-line react-hooks/exhaustive-deps
  // A tela de agora, salva a cada mudança: é a que volta depois de uma atualização.
  useEffect(() => {
    saveScreen({ uid: profile.uid, section, activeRoomId, selectedRoomId, rankingRoomIds, eventsRoomIds, notificationId, settingsOpen, bigPicture: bigPicture.active });
  }, [profile.uid, section, activeRoomId, selectedRoomId, rankingRoomIds, eventsRoomIds, notificationId, settingsOpen, bigPicture.active]);
  // Presença em todas as salas abertas: online na que está na tela, away nas outras.
  const liveVideoId = live.state.status === "live" ? videoIdFromUrl(live.state.watch_url) : null;
  // Jogo aberto na conta (aqui, no MiSTer ou pelo celular): aparece na lista de jogadores das salas.
  const accountPlaying = useAccountPlaying();
  usePresenceHeartbeat(profile.uid, openRoomIds, section === "collection" ? activeRoomId : null, recordingRoomId,
    liveVideoId && live.state.game_id ? { roomId: live.state.game_id, videoId: liveVideoId } : null, presenceMode === "away",
    accountPlaying ? { gameId: accountPlaying.gameId, title: accountPlaying.title, kind: accountPlaying.kind } : null, presenceMode === "invisible");
  // Fechar a aba sai da sala (chat e lista de jogadores): pede confirmação, o × é fácil de clicar sem querer.
  const [closingRoomId, setClosingRoomId] = useState<string | null>(null);
  const closingRoom = rooms.find((room) => room.id === closingRoomId) ?? null;
  const closeDialogRef = useDialogFocus(closingRoom !== null, () => setClosingRoomId(null));
  // The player panel width also sizes the START GAME button above it.
  const playersPanel = usePlayersPanel();
  // Tutorial da primeira vez (importar os jogos e jogar), uma vez por conta neste PC.
  const tutorial = useFirstRunTutorial(profile.uid, rooms);

  // Um jogo despublicado sai do catálogo: a aba dele fecha. Catálogo ainda vazio (carregando) não
  // fecha nada: as abas guardadas voltariam vazias.
  useEffect(() => {
    if (rooms.length === 0) return;
    const valid = (id: string) => rooms.some((room) => room.id === id);
    setOpenRoomIds((current) => (current.every(valid) ? current : current.filter(valid)));
    setActiveRoomId((current) => (current === null || valid(current) ? current : null));
  }, [rooms]);

  // Com 5 salas abertas, abrir outra pergunta qual sair (a nova entra no lugar dela).
  const [pendingOpen, setPendingOpen] = useState<{ id: string; tab?: "ranking" | "events" } | null>(null);
  const pendingRoom = rooms.find((room) => room.id === pendingOpen?.id) ?? null;
  const limitDialogRef = useDialogFocus(pendingRoom !== null, () => setPendingOpen(null));

  function enterRoom(id: string, tab: "ranking" | "events" | undefined, replacing?: string) {
    if (replacing) {
      void leaveRoomPresence(replacing, profile.uid);
      clearRoomSession(profile.uid, replacing);
      setRankingRoomIds((current) => current.filter((roomId) => roomId !== replacing));
      setEventsRoomIds((current) => current.filter((roomId) => roomId !== replacing));
    }
    roomJoinedAt(profile.uid, id);
    setOpenRoomIds((current) => {
      if (current.includes(id)) return current;
      return replacing && current.includes(replacing) ? current.map((roomId) => (roomId === replacing ? id : roomId)) : [...current, id];
    });
    setActiveRoomId(id);
    onSelectRoom(id);
    setSection("collection");
    if (tab === "ranking") setRanking(id, true);
    if (tab === "events") setEvents(id, true);
  }
  function openGame(id: string, tab?: "ranking" | "events") {
    if (!openRoomIds.includes(id) && openRoomIds.length >= MAX_OPEN_ROOMS) { setPendingOpen({ id, tab }); return; }
    enterRoom(id, tab);
  }
  function activateRoom(id: string) { setActiveRoomId(id); onSelectRoom(id); }
  function closeRoom(id: string) {
    void leaveRoomPresence(id, profile.uid);
    // Saiu da sala: ao voltar, o chat começa limpo.
    clearRoomSession(profile.uid, id);
    const index = openRoomIds.indexOf(id);
    const remaining = openRoomIds.filter((roomId) => roomId !== id);
    setOpenRoomIds(remaining);
    setRankingRoomIds((current) => current.filter((roomId) => roomId !== id));
    setEventsRoomIds((current) => current.filter((roomId) => roomId !== id));
    if (activeRoomId === id) {
      const next = remaining[Math.min(index, remaining.length - 1)] ?? null;
      setActiveRoomId(next);
      if (next) onSelectRoom(next);
    }
  }
  // Telas do palco que ficam montadas ao trocar de aba (voltar mantém chat, rolagem, filtros): a
  // coleção, cada sala aberta e o Ranking e os Eventos de cada sala depois da primeira visita.
  const stageRoomIds = activeRoom && !openRoomIds.includes(activeRoom.id) ? [...openRoomIds, activeRoom.id] : openRoomIds;
  const [visitedViews, setVisitedViews] = useState<string[]>([]);
  const shownView = activeRoom === null ? null : rankingRoomIds.includes(activeRoom.id) ? `ranking:${activeRoom.id}` : eventsRoomIds.includes(activeRoom.id) ? `events:${activeRoom.id}` : null;
  useEffect(() => {
    setVisitedViews((current) => {
      const kept = current.filter((view) => stageRoomIds.includes(view.slice(view.indexOf(":") + 1)));
      const next = shownView && !kept.includes(shownView) ? [...kept, shownView] : kept;
      return next.length === current.length && next.every((view, index) => view === current[index]) ? current : next;
    });
  }, [shownView, stageRoomIds.join("|")]); // eslint-disable-line react-hooks/exhaustive-deps

  // Jogo sem ranking ainda (sem script de validação nem leitura da memória): sem as abas Ranking e Eventos.
  function hasRanking(id: string) {
    const room = rooms.find((candidate) => candidate.id === id);
    return !room || isSupported(room);
  }
  // Abas guardadas de um jogo que ficou sem ranking (ou de uma versão anterior): fecham.
  useEffect(() => {
    const keep = (current: string[]) => (current.every(hasRanking) ? current : current.filter(hasRanking));
    setRankingRoomIds(keep);
    setEventsRoomIds(keep);
  }, [rooms]); // eslint-disable-line react-hooks/exhaustive-deps
  function setRanking(id: string, open: boolean) {
    if (open && !hasRanking(id)) return;
    setRankingRoomIds((current) => (open ? [...current.filter((roomId) => roomId !== id), id] : current.filter((roomId) => roomId !== id)));
    if (open) setEventsRoomIds((current) => current.filter((roomId) => roomId !== id));
  }
  function setEvents(id: string, open: boolean) {
    if (open && !hasRanking(id)) return;
    setEventsRoomIds((current) => (open ? [...current.filter((roomId) => roomId !== id), id] : current.filter((roomId) => roomId !== id)));
    if (open) setRankingRoomIds((current) => current.filter((roomId) => roomId !== id));
  }
  const isLibrary = section === "collection";
  // Versão instalada (tauri.conf.json), no rodapé: acompanha cada atualização sozinha.
  const [version, setVersion] = useState<string | null>(null);
  useEffect(() => { if (isTauri()) getVersion().then(setVersion).catch(() => {}); }, []);
  // Interface em uso (embutida ou a publicada sem instalador): passando o mouse na versão do rodapé.
  const [uiBuilt, setUiBuilt] = useState<string | null>(null);
  useEffect(() => {
    if (!isTauri()) return;
    invoke<{ embutida: string; ativa: string | null }>("interface_versao")
      .then((v) => setUiBuilt(v.ativa ?? v.embutida ?? null))
      .catch(() => {});
  }, []);

  // Menu de navegação no topo: "Minhas coleções" fixo; na sala, o jogo e o Ranking dele (sempre à
  // mostra, para abrir o ranking dali). A tela atual fica marcada; em outras telas (notificações,
  // perfil…) Minhas coleções é um botão de volta.
  function showCollection() { setSection("collection"); setActiveRoomId(null); }
  function showRoom(id: string) { setSection("collection"); setRanking(id, false); setEvents(id, false); activateRoom(id); }
  // Em Minhas coleções, o jogo selecionado já aparece no menu (sala e Ranking como atalhos); a
  // marcação vermelha fica só na tela atual.
  const selectedRoom = rooms.find((room) => room.id === selectedRoomId) ?? null;
  // START GAME acts on the game of the selected tab, whatever the screen.
  const startRoom = activeRoom ?? selectedRoom;
  function showGameRoom(id: string) { if (openRoomIds.includes(id)) showRoom(id); else openGame(id); }
  const crumbRoom = isLibrary ? activeRoom ?? selectedRoom : null;
  const crumbs: { label: string; onClick: () => void; current: boolean; soon?: boolean }[] = [{ label: t("Minhas coleções"), onClick: showCollection, current: isLibrary && !activeRoom }];
  if (crumbRoom) {
    const inRoom = activeRoom !== null;
    const inRanking = inRoom && rankingRoomIds.includes(crumbRoom.id);
    const inEvents = inRoom && eventsRoomIds.includes(crumbRoom.id);
    crumbs.push({ label: crumbRoom.title, onClick: () => (inRoom ? showRoom(crumbRoom.id) : openGame(crumbRoom.id)), current: inRoom && !inRanking && !inEvents });
    // Ranking e Eventos só nos jogos com ranking (Ranked Mode disponível).
    if (isSupported(crumbRoom)) {
      crumbs.push({ label: t("Ranking"), onClick: () => (inRoom ? setRanking(crumbRoom.id, true) : openGame(crumbRoom.id, "ranking")), current: inRanking });
      // Eventos: depois do Ranking. Fora da sala, abre a sala já nessa aba.
      crumbs.push({ label: t("Eventos"), onClick: () => (inRoom ? setEvents(crumbRoom.id, true) : openGame(crumbRoom.id, "events")), current: inEvents && EVENTS_TAB_RELEASED, soon: !EVENTS_TAB_RELEASED });
    }
  }

  // Esc volta um nível no menu de navegação: Ranking → sala → Minhas coleções; telas internas
  // (Configurações, perfil…) → Minhas coleções. Não age com janela aberta (o Esc a fecha), ao
  // digitar nem no Big Picture (lá o Esc sai do modo).
  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      if (event.key !== "Escape" || event.defaultPrevented || bigPicture.active || visibleDialog()) return;
      const focused = document.activeElement;
      if (focused instanceof HTMLElement && focused.matches("input,select,textarea,[contenteditable=true]")) return;
      if (section !== "collection") { setSection("collection"); setActiveRoomId(null); }
      else if (activeRoomId && rankingRoomIds.includes(activeRoomId)) setRanking(activeRoomId, false);
      else if (activeRoomId && eventsRoomIds.includes(activeRoomId)) setEvents(activeRoomId, false);
      else if (activeRoomId) setActiveRoomId(null);
      else return;
      event.preventDefault();
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [section, activeRoomId, rankingRoomIds, eventsRoomIds, bigPicture.active]);

  return (
    <main ref={bigPicture.rootRef} style={{ "--players-panel-width": `min(${playersPanel.width}px, 45vw)` } as CSSProperties} className={`client-shell theme-${preferences.appearance} ${preferences.compact ? "dense-collection" : ""} ${bigPicture.active ? "big-picture" : ""}`}>
      <nav className="navigation-rail" aria-label={t("Navegação principal")}>
        {/* Menu lateral: só os jogos abertos (os mesmos das abas da sala). A Coleção, o Dashboard e as
            Configurações ficam fora daqui (aba "← Coleção" e menu do perfil). */}
        <div ref={railDrag.listRef} className={`navigation-tabs ${openRoomIds.length >= MAX_OPEN_ROOMS ? "is-full" : ""}`}>
          {openRoomIds.map((id) => {
            const room = rooms.find((candidate) => candidate.id === id);
            if (!room) return null;
            // O item (não girado) é o que se arrasta; o botão dentro dele é girado 180° (texto vertical).
            return <div key={id} ref={railDrag.register(id)} className={`rail-room-item ${railDrag.draggingId === id ? "is-dragging" : ""}`} style={railDrag.styleFor(id)}
              onPointerDown={(event) => railDrag.onPointerDown(event, id, ".rail-room-close")}
              // Botão do meio (scroll) fecha a sala, como o ×; o mousedown evita a rolagem automática.
              onMouseDown={(event) => { if (event.button === 1) event.preventDefault(); }}
              onAuxClick={(event) => { if (event.button === 1) { event.preventDefault(); setClosingRoomId(id); } }}>
              <button type="button" className="rail-room" title={room.title} aria-current={section === "collection" && activeRoomId === id ? "page" : undefined}
                onClick={() => { if (railDrag.consumeClick()) return; setSection("collection"); activateRoom(id); }}>
                {recordingRoomId === id && <span className="rail-room-recording" aria-label={t("Em partida")} />}
                <span className="rail-room-title">{room.title}</span>
              </button>
              <button type="button" className="rail-room-close" aria-label={t("Fechar sala de {game}", { game: room.title })} title={t("Fechar")} onClick={() => setClosingRoomId(id)}>×</button>
            </div>;
          })}
        </div>
        <div className="profile-menu-anchor">
          {/* Avisos, Configurações e status: separados dos jogos abertos por uma linha. */}
          <div className="rail-tools">
            <NotificationBell items={notifications.items} unread={notifications.unread} error={notifications.error} onOpen={openNotification} onSeen={notifications.markSeen} />
          </div>
          <button type="button" className="rail-settings" data-tutorial="settings-button" aria-label={t("Configurações")} title={t("Configurações")} aria-haspopup="dialog" onClick={() => { setProfileMenuOpen(false); setSettingsOpen(true); }}>
            <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true"><circle cx="12" cy="12" r="3.2" /><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.6 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.6-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z" /></svg>
          </button>
          <button ref={profileButtonRef} className="rail-avatar" type="button" aria-label={t("Status de {name}", {name:profile.displayName})} aria-expanded={profileMenuOpen} aria-controls="profile-actions" onClick={() => setProfileMenuOpen(!profileMenuOpen)}>
            <img className="avatar-img" src={myPublic.profile?.avatar || DEFAULT_AVATAR} alt="" />
            <span className={`presence-dot rail-status is-${presenceMode}`} aria-hidden="true" />
          </button>
          {profileMenuOpen && <div id="profile-actions" ref={profileMenuRef} className="profile-menu" role="menu" onKeyDown={(event) => { if (event.key === "Escape") { event.stopPropagation(); setProfileMenuOpen(false); } }}>
            <strong>{profile.displayName}</strong><span className="muted">{myPublic.profile ? `@${myPublic.profile.handle}` : t("Conta Google")}</span>
            {([["online", "Online"], ["away", "Ausente"], ["invisible", "Invisível"]] as const).map(([mode, label]) => (
              <button key={mode} role="menuitemradio" aria-checked={presenceMode === mode} className="presence-option" onClick={() => { savePresenceMode(mode); setProfileMenuOpen(false); }}>
                <span className={`presence-dot is-${mode}`} aria-hidden="true" /> {t(label)}{presenceMode === mode && <span aria-hidden="true"> ✓</span>}
              </button>
            ))}
            <button role="menuitem" onClick={() => { setProfileMenuOpen(false); void onSignOut(); }}>{t("Sair da conta")}</button>
          </div>}
        </div>
      </nav>
      <header className="client-topbar">
        <nav className="topbar-breadcrumb" aria-label={t("Você está em")}>
          <ol>
            {crumbs.map((crumb, index) => {
              return (
                <li key={index}>
                  {crumb.soon
                    ? <button type="button" className="crumb is-soon" disabled title={t("Em breve")}><span className="crumb-label">{crumb.label}</span><small className="coming-soon-tag">{t("Em breve")}</small></button>
                    : crumb.current
                    ? <span className="crumb" aria-current="page" title={crumb.label} data-tutorial={CRUMB_TARGETS[index]}><span className="crumb-label">{crumb.label}</span></span>
                    : <button type="button" className="crumb" onClick={crumb.onClick} title={crumb.label} data-tutorial={CRUMB_TARGETS[index]}><span className="crumb-label">{crumb.label}</span></button>}
                </li>
              );
            })}
          </ol>
        </nav>
        {AMBIENTE === "dev" && <span className="env-badge" title={t("Firestore e login nos emuladores locais (Docker). Nada aqui chega à produção.")}>{t("DESENVOLVIMENTO")}</span>}
        {AMBIENTE === "prd" && import.meta.env.DEV && <span className="env-badge is-production" title={t("Versão em desenvolvimento ligada aos dados reais: o que você fizer vale para os jogadores.")}>{t("DEV · PRODUÇÃO")}</span>}
        <div className="client-status-group">
          {live.state.status === "live" || live.state.status === "preparing" || live.state.status === "connecting" ? <>
            {live.state.status === "live" ? (
              // No ar: microfone desligado (a live leva só o som do jogo) e a pílula LIVE.
              <div className="live-indicator" role="status" aria-label={t("Ao vivo no YouTube, sem microfone")} title={`${liveRoom?.title ?? "YouTube"}${liveCountdown ? ` · ${liveCountdown}` : ""}`}>
                <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                  <path d="M9 9v3a3 3 0 0 0 5.1 2.1M15 9.3V5a3 3 0 0 0-5.9-.7" /><path d="M19 11a7 7 0 0 1-1.1 3.8M5 11a7 7 0 0 0 11.4 5.4M12 18v3M3 3l18 18" />
                </svg>
                <span className="live-pill">LIVE</span>
              </div>
            ) : <>
              <div className="client-status recording" role="status"><span className="status-dot" />{t("PREPARANDO LIVE")}</div>
              <span className="client-status-caption">{t("Conectando ao YouTube…")}</span>
            </>}
          </> : (
            // Estado global do jogador: gravando, jogando ou treinando (em qualquer aparelho, com
            // STOP) ou disponível para jogar.
            <PlayerStatus uid={profile.uid} recording={recordingRoom ? { title: recordingRoom.title } : null} practiceGames={practiceGames} />
          )}
        </div>
        {notifications.version?.update_required && notifications.version.latest && <p className="update-required" role="alert">{t("Atualize o ShmupX Client para a versão {version} para continuar jogando.", { version: notifications.version.latest })}</p>}
        {!autoUpdateActive && !notifications.version?.update_required && notifications.version?.update_available && notifications.version.latest && <p className="update-available">{t("Versão {version} disponível.", { version: notifications.version.latest })}</p>}
        {autoUpdate.state.status === "downloading" && (
          <p className="update-available" role="status">
            {t("Baixando a versão {version}…", { version: autoUpdate.state.version })}
            {autoUpdate.state.progress !== null && ` ${Math.round(autoUpdate.state.progress * 100)}%`}
          </p>
        )}
        {autoUpdate.state.status === "ready" && (
          <p className="update-available" role="status">
            {autoUpdate.countdown !== null
              ? t("Atualizando para a versão {version} em {seconds} s.", { version: autoUpdate.state.version, seconds: autoUpdate.countdown })
              : t("Versão {version} pronta.", { version: autoUpdate.state.version })}{" "}
            <button type="button" className="text-action" onClick={() => void autoUpdate.installNow()} disabled={updateBusy} title={updateBusy ? t("Feche o jogo antes de atualizar.") : undefined}>
              {autoUpdate.countdown !== null ? t("Atualizar agora") : t("Reiniciar e atualizar")}
            </button>
            {autoUpdate.countdown !== null && (
              <>
                {" "}
                <button type="button" className="text-action" onClick={autoUpdate.postpone}>{t("Depois")}</button>
              </>
            )}
          </p>
        )}
        {autoUpdate.state.status === "installing" && <p className="update-available" role="status">{t("Atualizando para a versão {version}. O ShmupX volta em instantes.", { version: autoUpdate.state.version })}</p>}
        {autoUpdate.state.status === "idle" && interfaceUpdate.ready && (
          <p className="update-available" role="status">
            {interfaceUpdate.countdown !== null
              ? t("Interface do ShmupX atualizada: recarregando em {seconds} s.", { seconds: interfaceUpdate.countdown })
              : t("Interface do ShmupX atualizada.")}{" "}
            <button type="button" className="text-action" onClick={() => void interfaceUpdate.applyNow()} disabled={updateBusy || interfaceUpdate.applying} title={updateBusy ? t("Feche o jogo antes de atualizar.") : undefined}>
              {t("Recarregar agora")}
            </button>
            {interfaceUpdate.countdown !== null && (
              <>
                {" "}
                <button type="button" className="text-action" onClick={interfaceUpdate.postpone}>{t("Depois")}</button>
              </>
            )}
          </p>
        )}
        {/* START GAME / STOP GAME: the same as clicking the coin, or the global STOP. The HOW TO USE
            topics are now under Settings › Interface › Tutorial. */}
        <GameControlButton uid={profile.uid} gameId={startRoom?.id ?? null} onShowGame={showGameRoom} recording={Boolean(recordingRoom)} practiceGames={practiceGames}
          liveOn={liveActive(live.state)} liveEnding={live.state.status === "ending"} onStopLive={live.stop} />
      </header>
      <div className="client-content">
      {bigPicture.error && <p className="mode-error" role="alert">{t(bigPicture.error)}</p>}
      {/* Telas do menu do perfil: voltar para a Coleção (a tela principal). */}
      {section === "submissions" && <SubmissionsPage runs={runs} rooms={rooms} onOpenGame={openGame} />}
      {section === "subscription" && <SubscriptionPage onEvents={() => setSection("events")} />}
      {section === "home" && <HomePage rooms={rooms} recordingRoomId={recordingRoomId} onNavigate={setSection} onOpenGame={openGame} />}
      {section === "events" && <EventsPage />}
      {section === "ranking" && <RankingPage rooms={rooms} />}
      {settingsOpen && (
        <div className="controller-dialog-backdrop" onMouseDown={(event) => { if (event.target === event.currentTarget) setSettingsOpen(false); }}>
          <div ref={settingsDialogRef} role="dialog" aria-modal="true" aria-label={t("Configurações")} tabIndex={-1} className="controller-dialog settings-modal">
            <header>
              <div><h2>{t("Configurações")}</h2></div>
              <DialogClose onClick={() => setSettingsOpen(false)} />
            </header>
            <div className="controller-dialog-body">
              <SettingsPage rooms={rooms} preferences={preferences} onPreferences={(next) => { setPreferences(next); setLanguage(next.language); }} storageError={storageError}
                onNavigate={(next) => { setSettingsOpen(false); setSection(next); }} profile={profile} onProfile={onProfile}
                onReplayTutorial={() => { setSettingsOpen(false); setHowToOpen(true); }} />
            </div>
          </div>
        </div>
      )}
      {section === "help" && <HelpPage />}
      {section === "notification" && <NotificationPage id={notificationId} items={notifications.items} onSelect={setNotificationId} onRead={notifications.reload} />}
      {/* Sala aberta (sem o ranking): o painel de jogadores sobe até a altura das abas. */}
      <div className="client-workspace" hidden={!isLibrary}>
        {/* As abas de cima saíram por enquanto: os jogos abertos ficam no menu lateral. */}
        <div className="room-stage">
          <StageView hidden={activeRoom !== null} shown={isLibrary}>
            <CollectionPane uid={profile.uid} rooms={rooms} runs={runs} selectedRoomId={selectedRoomId} recordingRoomId={recordingRoomId} onSelectRoom={onSelectRoom} onOpenRoom={openGame} compact={false} bigPicture={bigPicture.active} />
          </StageView>
          {stageRoomIds.map((id) => {
            const room = rooms.find((candidate) => candidate.id === id);
            if (!room) return null;
            const active = activeRoom?.id === id;
            const ranking = `ranking:${id}`;
            const events = `events:${id}`;
            return (
              <Fragment key={id}>
                <StageView hidden={!active || shownView !== null} shown={isLibrary}>
                  {renderRoom(room, { openRanking: () => setRanking(id, true), showCollection: () => setActiveRoomId(null) })}
                </StageView>
                {(shownView === ranking || visitedViews.includes(ranking)) && (
                  <StageView hidden={shownView !== ranking} shown={isLibrary}>
                    <RoomRankingView room={room} runs={runs} uid={profile.uid} playerName={myPublic.profile?.handle ?? ""} />
                  </StageView>
                )}
                {(shownView === events || visitedViews.includes(events)) && (
                  <StageView hidden={shownView !== events} shown={isLibrary}>
                    <RoomRankingView room={room} runs={runs} uid={profile.uid} playerName={myPublic.profile?.handle ?? ""} events />
                  </StageView>
                )}
              </Fragment>
            );
          })}
        </div>
      </div>
      </div>
      {pendingRoom && pendingOpen && (
        <RoomLimitDialog dialogRef={limitDialogRef} max={MAX_OPEN_ROOMS} entering={pendingRoom} recordingRoomId={recordingRoomId} myUid={profile.uid}
          rooms={openRoomIds.map((id) => rooms.find((room) => room.id === id)).filter((room): room is GameRoom => room !== undefined)}
          onPick={(id) => { enterRoom(pendingOpen.id, pendingOpen.tab, id); setPendingOpen(null); }} onClose={() => setPendingOpen(null)} />
      )}
      {closingRoom && (
        <div className="controller-dialog-backdrop">
          <div ref={closeDialogRef} role="dialog" aria-modal="true" aria-labelledby="close-room-title" tabIndex={-1} className="controller-dialog close-room-dialog">
            <header>
              <div>
                <h2 id="close-room-title">{t("Sair da sala de {game}?", { game: closingRoom.title })}</h2>
                <p>{t("Você sai do chat e da lista de jogadores desta sala. Para voltar, abra o jogo de novo na coleção.")}</p>
                {recordingRoomId === closingRoom.id && <p className="mode-error" role="alert">{t("Há uma run em andamento nesta sala: ela continua até você parar.")}</p>}
              </div>
            </header>
            <footer>
              <button type="button" className="secondary-action" onClick={() => setClosingRoomId(null)}>{t("Cancelar")}</button>
              <button type="button" className="primary-action" onClick={() => { closeRoom(closingRoom.id); setClosingRoomId(null); }}>{t("Sair da sala")}</button>
            </footer>
          </div>
        </div>
      )}
      {/* O gabinete do Client: um só, desenhado na Coleção ou na sala que está à mostra. */}
      <CabinetHost />
      {howToOpen && <HowToUseDialog onClose={() => setHowToOpen(false)} onPick={(topic: TutorialTopic) => { setHowToOpen(false); setSettingsOpen(false); showCollection(); tutorial.start(topic); }} />}
      {tutorial.active && <FirstRunTutorial key={tutorial.topic} topic={tutorial.topic} rooms={rooms} currentRoomId={isLibrary ? activeRoom?.id ?? selectedRoomId : null} paused={bigPicture.active} onExit={tutorial.finish} />}
      <footer className="client-footer"><span><i className={`status-dot ${recordingRoom ? "is-recording" : ""}`} />{recordingRoom ? t("Em partida · {game}", {game:recordingRoom.title}) : t("Nenhuma partida em andamento")}</span><LibrarySyncStatus /><span>{bigPicture.active && <>{bigPicture.controller} · </>}<span className="footer-version" title={uiBuilt ? t("Interface de {date}", { date: new Date(uiBuilt).toLocaleString() }) : undefined}>SHMUPX CLIENT{version && ` v${version}`}</span></span></footer>
    </main>
  );
}
