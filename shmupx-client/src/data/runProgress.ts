export interface RunProgress {
  /** Loop the run was in, for games with loops. No game reports it yet. */
  loop?: number | null;
  /** Furthest stage reached (1 is the first), within `loop` when there is one. */
  stage?: number | null;
  /** The run finished the game. */
  cleared?: boolean;
}

/**
 * Text of the PROGRESS cell: `1-2` or `1-ALL` with loops, `ALL` or `Stage 3` without them.
 * With a loop, a known stage is the furthest point and wins over `cleared`, so a run that finished the
 * game and went on keeps its stage. `null` when the run carries no progress at all. The 1CC badge is
 * drawn next to the text by the caller.
 */
export function formatRunProgress({ loop, stage, cleared }: RunProgress, stageLabel: (stage: number) => string): string | null {
  const hasStage = typeof stage === "number";
  if (loop) {
    if (hasStage) return `${loop}-${stage}`;
    return cleared ? `${loop}-ALL` : null;
  }
  if (cleared) return "ALL";
  return hasStage ? stageLabel(stage) : null;
}
