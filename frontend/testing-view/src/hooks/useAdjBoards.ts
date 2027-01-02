import { useEffect, useState } from "react";
import type { BoardName } from "../types/data/board";

interface AdjBoardsOptions {
  /** ADJ branch to list. Without it, the ADJ the backend downloaded last. */
  branch?: string;
  /** Do not ask for them: they are already known. */
  skip?: boolean;
}

/**
 * The boards the ADJ declares, read by Electron, for when there is no backend
 * to ask. Empty until they arrive, or if they cannot be read.
 */
export function useAdjBoards({ branch, skip = false }: AdjBoardsOptions) {
  const [boards, setBoards] = useState<BoardName[]>([]);

  useEffect(() => {
    if (skip || !window.electronAPI) return;
    let active = true;
    window.electronAPI.getAdjBoards(branch).then(
      (names) => {
        if (active) setBoards(names);
      },
      (error: unknown) => console.error("Error listing ADJ boards:", error),
    );
    return () => {
      active = false;
    };
  }, [branch, skip]);

  return boards;
}
