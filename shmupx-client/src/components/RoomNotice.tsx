import { useState, type ReactNode } from "react";
import { useI18n } from "../i18n";

/** Notices closed in this session that must stay closed when the screen mounts again. */
const remembered = new Set<string>();

/**
 * A quick notice of the game room, with an × on the right to close it. `id` names the message: a new
 * one shows again. `remember`: for messages whose source outlives the screen (the outcome of a run).
 */
export default function RoomNotice({ id, tone = "", role = "status", remember, onClose, children }: {
  id: string;
  tone?: string;
  role?: "status" | "alert";
  remember?: boolean;
  onClose?: () => void;
  children: ReactNode;
}) {
  const { t } = useI18n();
  const [closed, setClosed] = useState<string | null>(null);
  if (closed === id || (remember && remembered.has(id))) return null;
  const close = () => {
    if (remember) remembered.add(id);
    setClosed(id);
    onClose?.();
  };
  return (
    <p className={`room-banner is-dismissible ${tone}`} role={role}>
      {children}
      <button type="button" className="room-banner-close" aria-label={t("Fechar")} title={t("Fechar")} onClick={close}>×</button>
    </p>
  );
}
