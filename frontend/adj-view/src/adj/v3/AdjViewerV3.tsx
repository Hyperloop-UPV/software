// The v3 viewer: the shared tabs fed with normalized data, plus what only v3 has.
import { Shield } from "lucide-react";
import { useMemo } from "react";
import { AdjViewerTabs, type ExtraTab, type GeneralSectionData } from "../v2/AdjViewerTabs";
import { normalizeBoards } from "./normalize";
import { ProtectionsTab } from "./ProtectionsTab";
import type { AdjArchiveV3 } from "./types";

const EXTRA_TABS: ExtraTab[] = [
  {
    value: "protections",
    label: "Protections",
    icon: Shield,
    render: ({ boards, onJumpToMeasurement }) => (
      <ProtectionsTab boards={boards} onJumpToMeasurement={onJumpToMeasurement} />
    ),
  },
];

function protectionTypeSection(adjData: AdjArchiveV3): GeneralSectionData {
  const entries = Object.entries(adjData.general_info.protectionTypes ?? {}).flatMap(([name, { text, textTime }]) => [
    [name, text],
    ...(textTime ? [[`${name} (with time)`, textTime]] : []),
  ]);
  return { title: "Protection types", data: Object.fromEntries(entries) };
}

export function AdjViewerV3({ adjData }: { adjData: AdjArchiveV3 }) {
  const boards = useMemo(() => normalizeBoards(adjData), [adjData]);
  const generalSections = useMemo(() => [protectionTypeSection(adjData)], [adjData]);

  return (
    <AdjViewerTabs
      boards={boards}
      generalInfo={adjData.general_info}
      extraTabs={EXTRA_TABS}
      extraGeneralSections={generalSections}
    />
  );
}
