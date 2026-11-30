import { useEffect, useState, type MouseEvent } from "react";
import { IconCheck, IconCopy } from "./Icons";

interface CopyButtonProps {
  value: string;
  /** Descreve o que é copiado, para leitores de tela (ex.: "Copiar link"). */
  label: string;
}

/** Ícone que copia `value` para a área de transferência e confirma com um check. */
export default function CopyButton({ value, label }: CopyButtonProps) {
  const [copied, setCopied] = useState(false);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    if (!copied && !failed) return;
    const timer = window.setTimeout(() => {
      setCopied(false);
      setFailed(false);
    }, 1500);
    return () => window.clearTimeout(timer);
  }, [copied, failed]);

  async function copy(event: MouseEvent) {
    // Dentro de linhas clicáveis: copiar não abre o painel.
    event.stopPropagation();
    try {
      await navigator.clipboard.writeText(value);
      setFailed(false);
      setCopied(true);
    } catch {
      setCopied(false);
      setFailed(true);
    }
  }

  let title = label;
  let tone = "text-zinc-500 hover:bg-white/5 hover:text-zinc-200";
  if (copied) {
    title = "Copiado";
    tone = "text-emerald-300";
  } else if (failed) {
    title = "Falha ao copiar";
    tone = "text-red-300";
  }

  return (
    <button
      type="button"
      onClick={(event) => void copy(event)}
      title={title}
      aria-label={title}
      className={`inline-flex h-6 w-6 flex-shrink-0 items-center justify-center rounded transition-colors focus-visible:ring-2 focus-visible:ring-cyan-400/50 focus-visible:outline-none ${
        tone
      }`}
    >
      {copied ? <IconCheck width={14} height={14} /> : <IconCopy width={14} height={14} />}
    </button>
  );
}
