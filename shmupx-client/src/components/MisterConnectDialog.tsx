import { createPortal } from "react-dom";
import { useI18n } from "../i18n";
import { useCatalog } from "../data/useCatalog";
import { useDialogFocus } from "./useDialogFocus";
import DialogClose from "./DialogClose";
import MisterConnect from "./MisterConnect";

/**
 * Conectar MiSTer FPGA numa janela própria (a mesma tela de Importar jogos › MiSTer FPGA): aberta
 * pela ficha quando o vídeo vai para a TV do MiSTer e o MiSTer não respondeu. Conectou, segue para
 * a escolha do modo (`onConnected`).
 */
export default function MisterConnectDialog({ onClose, onConnected }: { onClose: () => void; onConnected: () => void }) {
  const { t } = useI18n();
  const ref = useDialogFocus(true, onClose);
  // Com o catálogo, conectar também lê os jogos do MiSTer e monta o menu ShmupX dele.
  const rooms = useCatalog(true);
  return createPortal(
    <div className="controller-dialog-backdrop">
      <div ref={ref} role="dialog" aria-modal="true" aria-labelledby="mister-connect-title" tabIndex={-1} className="controller-dialog import-games-dialog">
        <header>
          <div><h2 id="mister-connect-title">{t("Conectar {platform}", { platform: t("MiSTer FPGA") })}</h2><p>{t("Jogos do MiSTer na rede")}</p></div>
          <div className="import-header-actions"><DialogClose onClick={onClose} /></div>
        </header>
        <div className="controller-dialog-body">
          <p className="mode-error" role="status">{t("O vídeo do jogo vai para a TV do MiSTer (Monitor CRT no MiSTer), mas o MiSTer não respondeu. Conecte o MiSTer para jogar.")}</p>
          <div className="import-platform-heading"><span className="platform-mark" aria-hidden="true">M</span><h3>{t("MiSTer FPGA")}</h3></div>
          <p className="muted">{t("Informe o IP do MiSTer (Menu › Sistema mostra o endereço). Os jogos de arcade, Mega Drive e Neo Geo dele que têm sala no ShmupX ficam marcados na coleção, e as partidas valem para o ranking.")}</p>
          <MisterConnect rooms={rooms} onConnected={onConnected} />
        </div>
      </div>
    </div>,
    document.body,
  );
}
