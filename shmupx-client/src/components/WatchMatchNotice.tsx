import { useEffect } from "react";
import RoomNotice from "./RoomNotice";
import { invoke } from "@tauri-apps/api/core";
import { useI18n } from "../i18n";
import { dismissWatch, stopWatching, useWatchState, type WatchKind, type WatchProblem, type WatchState } from "../data/watchMatch";
import { useDialogFocus } from "./useDialogFocus";
import DialogClose from "./DialogClose";

type Translate = ReturnType<typeof useI18n>["t"];
interface Content { title: string; text: string; steps: string[] }

/** What is different when watching the replay of a run; the other problems read like a live match. */
function replayContent(problem: WatchProblem, name: string, game: string, t: Translate): Content {
  switch (problem) {
    case "game-open":
      return {
        title: t("Feche o seu jogo para assistir"),
        text: t("O replay abre no ShmupX Emulator deste computador, e só um jogo fica aberto por vez."),
        steps: [t("Feche o seu jogo (Parar jogo)."), t("Depois, clique no vídeo de novo.")],
      };
    case "offline":
      return {
        title: t("Não conseguimos baixar o replay"),
        text: t("O replay da partida de {name} não chegou até este computador.", { name }),
        steps: [t("Confira se este computador está conectado à internet."), t("Depois, clique no vídeo de novo.")],
      };
    case "rom-missing":
      return {
        title: t("Você precisa de {game} para assistir", { game }),
        text: t("A partida é refeita no seu ShmupX Emulator, com o seu jogo. O ROM de {game} não está na pasta de ROMs deste computador.", { game }),
        steps: [t("Coloque o ROM de {game} (arquivo .zip) na pasta roms, ao lado do ShmupX.", { game }), t("Depois, clique no vídeo de novo.")],
      };
    case "version":
      return {
        title: t("Replay de outra versão do ShmupX"),
        text: t("Um replay só toca na mesma versão do ShmupX Emulator em que a partida foi jogada."),
        steps: [t("Se o seu ShmupX Client está desatualizado, atualize e tente outra vez.")],
      };
    case "rom-different":
      return {
        title: t("O seu {game} é diferente do da partida", { game }),
        text: t("Para assistir, o ROM do jogo tem que ser exatamente o mesmo da partida."),
        steps: [t("Troque o ROM de {game} na sua pasta de ROMs pela versão que o ShmupX usa e tente outra vez.", { game })],
      };
    case "desync":
      return {
        title: t("O replay parou aqui"),
        text: t("A reprodução deixou de ser igual à partida gravada, então paramos para não mostrar algo errado."),
        steps: [t("Feche a janela do ShmupX Emulator.")],
      };
    case "failed":
      return {
        title: t("Não deu para abrir o replay"),
        text: t("Algo impediu o replay de abrir aqui."),
        steps: [t("Feche a janela do ShmupX Emulator, se ela abriu, e clique no vídeo de novo.")],
      };
    case "unavailable":
      return {
        title: t("Replay indisponível"),
        text: t("Não há gravação desta partida para assistir."),
        steps: [],
      };
    default:
      return content(problem, name, game, t);
  }
}

/** Textos para quem não entende de emulador: o que houve e o que fazer, sem termos técnicos. */
function content(problem: WatchProblem, name: string, game: string, t: Translate): Content {
  switch (problem) {
    case "game-open":
      return {
        title: t("Feche o seu jogo para assistir"),
        text: t("A partida de {name} abre no ShmupX Emulator deste computador, e só um jogo fica aberto por vez.", { name }),
        steps: [t("Feche o seu jogo (Parar jogo)."), t("Depois, clique duas vezes em {name} de novo.", { name })],
      };
    case "not-casting":
      return {
        title: t("Não dá para assistir a {name} agora", { name }),
        text: t("Só dá para assistir às partidas Ranked jogadas no ShmupX Emulator. Partidas no MiSTer, na Steam ou no Training não aparecem aqui."),
        steps: [t("Se {name} acabou de terminar a partida, espere começar outra e clique duas vezes de novo.", { name })],
      };
    case "starting":
      return {
        title: t("A partida de {name} está começando", { name }),
        text: t("Ainda não deu tempo de a partida chegar até aqui."),
        steps: [t("Espere uns 15 segundos e clique duas vezes no jogador de novo.")],
      };
    case "offline":
      return {
        title: t("Não conseguimos conectar à partida"),
        text: t("A partida de {name} não chegou até este computador.", { name }),
        steps: [t("Confira se este computador está conectado à internet."), t("Depois, clique duas vezes no jogador de novo.")],
      };
    case "rom-missing":
      return {
        title: t("Você precisa de {game} para assistir", { game }),
        text: t("A partida é refeita no seu ShmupX Emulator, com o seu jogo. O ROM de {game} não está na pasta de ROMs deste computador.", { game }),
        steps: [
          t("Coloque o ROM de {game} (arquivo .zip) na pasta roms, ao lado do ShmupX.", { game }),
          t("Depois, clique duas vezes no jogador de novo."),
        ],
      };
    case "version":
      return {
        title: t("Versões diferentes do ShmupX"),
        text: t("Você e {name} estão com versões diferentes do ShmupX Emulator. Para assistir, as duas têm que ser iguais.", { name }),
        steps: [t("Atualize o ShmupX Client para a versão mais nova."), t("Se você já está na mais nova, {name} precisa atualizar.", { name })],
      };
    case "rom-different":
      return {
        title: t("O seu {game} é diferente do de {name}", { game, name }),
        text: t("Para assistir, o ROM do jogo tem que ser exatamente o mesmo nos dois computadores."),
        steps: [t("Troque o ROM de {game} na sua pasta de ROMs pela versão que o ShmupX usa e tente outra vez.", { game })],
      };
    case "desync":
      return {
        title: t("A partida de {name} parou aqui", { name }),
        text: t("O que aparecia na sua tela deixou de ser igual à partida de {name}, então paramos para não mostrar algo errado.", { name }),
        steps: [t("Feche a janela do ShmupX Emulator."), t("Depois, clique duas vezes no jogador para assistir de novo.")],
      };
    case "failed":
    case "unavailable":
      return {
        title: t("Não deu para assistir"),
        text: t("Algo impediu a partida de {name} de abrir aqui.", { name }),
        steps: [t("Feche a janela do ShmupX Emulator, se ela abriu, e clique duas vezes no jogador de novo.")],
      };
  }
}

function WatchProblemDialog({ problem, kind, name, game, onClose }: { problem: WatchProblem; kind: WatchKind; name: string; game: string; onClose: () => void }) {
  const { t } = useI18n();
  const ref = useDialogFocus(true, onClose);
  const { title, text, steps } = (kind === "replay" ? replayContent : content)(problem, name, game, t);
  return (
    <div className="controller-dialog-backdrop" onMouseDown={(event) => { if (event.target === event.currentTarget) onClose(); }}>
      <div ref={ref} role="alertdialog" aria-modal="true" aria-labelledby="watch-problem-title" aria-describedby="watch-problem-text" tabIndex={-1} className="controller-dialog close-room-dialog launch-problem-dialog">
        <header>
          <div>
            <h2 id="watch-problem-title">{title}</h2>
            <p id="watch-problem-text">{text}</p>
          </div>
          <DialogClose onClick={onClose} />
        </header>
        {steps.length > 0 && <ol className="launch-problem-steps">{steps.map((step) => <li key={step}>{step}</li>)}</ol>}
        <footer>
          <span />
          <button type="button" className="primary-action" onClick={onClose}>{t("Entendi")}</button>
        </footer>
      </div>
    </div>
  );
}

function statusText({ kind, status, name }: WatchState, t: Translate): string {
  if (kind === "replay") {
    return status === "opening" ? t("Abrindo o replay de {name}…", { name })
      : status === "ended" ? t("O replay de {name} terminou.", { name })
      : status === "catchup" ? t("Adiantando o replay de {name}…", { name })
      : status === "watching" ? t("Reproduzindo o replay de {name} no ShmupX Emulator.", { name })
      : t("Preparando o replay de {name}…", { name });
  }
  return status === "opening" ? t("Abrindo a partida de {name}…", { name })
    : status === "waiting" ? t("Conectando à partida de {name}…", { name })
    : status === "catchup" ? t("Alcançando a partida de {name} ao vivo…", { name })
    : status === "buffering" ? t("Esperando a partida de {name} continuar…", { name })
    : status === "ended" ? t("A partida de {name} terminou.", { name })
    : t("Assistindo à partida de {name} no ShmupX Emulator.", { name });
}

/** Aviso enquanto assiste à partida de alguém (a partida abre numa janela do ShmupX Emulator): na sala,
 * a partida ao vivo; no ranking, o replay. */
export default function WatchMatchNotice({ roomId, kind }: { roomId: string; kind: WatchKind }) {
  const { t } = useI18n();
  const watch = useWatchState();
  // The viewer is looking at the game window, which stays on the last frame: say it there too.
  const endedPid = watch && watch.roomId === roomId && watch.kind === kind && watch.status === "ended" ? watch.pid : undefined;
  useEffect(() => {
    if (endedPid === undefined) return;
    invoke("emulator_show_message", { pid: endedPid, message: t("A partida terminou. Aperte Esc para fechar.") }).catch((error) => console.warn("watch: failed to show the message over the game:", error));
  }, [endedPid]);
  // Every open room keeps its screens mounted: only the one that asked shows the notice.
  if (!watch || watch.roomId !== roomId || watch.kind !== kind) return null;
  if (watch.status === "problem" && watch.problem) {
    return <WatchProblemDialog problem={watch.problem} kind={kind} name={watch.name} game={watch.game} onClose={dismissWatch} />;
  }
  return (
    <RoomNotice id={`${watch.kind}:${watch.name}:${watch.status}`} tone="watch-banner">
      <span>{statusText(watch, t)}</span>
      {watch.status !== "opening" && <button type="button" className="text-action" onClick={stopWatching}>{t(watch.status === "ended" ? "Fechar a janela" : "Parar de assistir")}</button>}
    </RoomNotice>
  );
}
