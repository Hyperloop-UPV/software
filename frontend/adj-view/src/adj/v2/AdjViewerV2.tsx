import { useMemo } from "react";
import { AdjViewerTabs, extractBoards } from "./AdjViewerTabs";
import type { AdjArchiveV2 } from "./types";

export function AdjViewerV2({ adjData }: { adjData: AdjArchiveV2 }) {
  const boards = useMemo(() => extractBoards(adjData), [adjData]);
  return <AdjViewerTabs boards={boards} generalInfo={adjData.general_info} />;
}
