import { useRef } from "react";
import { createPortal } from "react-dom";
import { useI18n } from "../i18n";
import { useDialogFocus } from "./useDialogFocus";
import DialogClose from "./DialogClose";

export function SpeakerIcon({ silent }: { silent: boolean }) {
  return (
    <svg viewBox="0 0 24 24" width="12" height="12" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round">
      <path d="M4 9h4l5-4v14l-5-4H4z" fill="currentColor" />
      {silent ? <path d="M17 9l5 6M22 9l-5 6" /> : <path d="M17 8.5a5 5 0 0 1 0 7M19.5 6a8.5 8.5 0 0 1 0 12" />}
    </svg>
  );
}

export function ExpandIcon() {
  return (
    <svg viewBox="0 0 24 24" width="12" height="12" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round">
      <path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5" />
    </svg>
  );
}

/**
 * Vídeo em janela centralizada: controles do player (volume, avanço) e restauração do tempo ao fechar.
 */
export function VideoModal({
  title,
  src,
  start,
  initialMuted = false,
  initialVolume = 0.6,
  onVolumeChange,
  onClose,
}: {
  title: string;
  src: string;
  start: number;
  initialMuted?: boolean;
  initialVolume?: number;
  onVolumeChange?: (volume: number, muted: boolean) => void;
  onClose: (time: number) => void;
}) {
  const { t } = useI18n();
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const close = () => onClose(videoRef.current?.currentTime ?? start);
  const ref = useDialogFocus(true, close);

  return createPortal(
    <div className="controller-dialog-backdrop video-modal-backdrop" onMouseDown={(event) => { if (event.target === event.currentTarget) close(); }}>
      <div ref={ref} role="dialog" aria-modal="true" aria-label={t("Vídeo de {game}", { game: title })} tabIndex={-1} className="video-modal">
        <header>
          <strong>{title}</strong>
          <DialogClose onClick={close} />
        </header>
        <video
          src={src}
          controls
          autoPlay
          loop
          playsInline
          ref={(video) => {
            videoRef.current = video;
            if (video && !video.dataset.ready) {
              video.dataset.ready = "1";
              video.currentTime = start;
              video.volume = initialVolume;
              video.muted = initialMuted;
            }
          }}
          onVolumeChange={(event) => onVolumeChange?.(event.currentTarget.volume, event.currentTarget.muted)}
        />
      </div>
    </div>,
    document.body,
  );
}
