// Maps a v3 archive onto the BoardMeta the shared tabs render.
//
// The measurement's alias becomes the BoardMeta `id`, because that is what
// packets list in `variables`; the v3 number goes to `numericId`. With that, the
// Packets, Network, Sockets and Throughput tabs work on v3 data unchanged.
import type { BoardMeta } from "../v2/AdjViewerTabs";
import type { AdjPacket, AdjSocket } from "../v2/types";
import { describeProtections } from "./protections";
import type { AdjArchiveV3, AdjBoardInfoV3, AdjMeasurementV3 } from "./types";

// A board's config lists its definition files, and the archive stores each one
// under its name without the extension. Follow that list instead of assuming
// `${board}_measurements`: some boards split or name their files differently.
function readFiles<T>(group: Record<string, unknown>, files: string[] | undefined, fallback: string[]): T[] {
  const keys = files?.map((file) => file.replace(/\.json$/, "")) ?? fallback;
  return keys.flatMap((key) => (Array.isArray(group[key]) ? (group[key] as T[]) : []));
}

export function normalizeBoards(adjData: AdjArchiveV3): BoardMeta[] {
  const protectionTypes = adjData.general_info.protectionTypes ?? {};

  return Object.entries(adjData.boards)
    .map(([name, group]) => {
      const info = group[name] as AdjBoardInfoV3 | undefined;
      const measurements = readFiles<AdjMeasurementV3>(group, info?.measurements, [`${name}_measurements`]);
      const packets = readFiles<AdjPacket>(group, info?.packets, ["packets", "orders"]);
      return {
        name,
        id: info?.board_id ?? 0,
        ip: info?.board_ip ?? "—",
        mac: info?.mac,
        measurements: measurements.map((m) => ({
          id: m.alias ?? String(m.id),
          numericId: typeof m.id === "number" ? m.id : undefined,
          name: m.name,
          type: m.type,
          podUnits: m.podUnits,
          displayUnits: m.displayUnits,
          enumValues: m.enumValues,
          protections: describeProtections(m, protectionTypes),
        })),
        packets: packets.filter((p) => p.type !== "order"),
        orders: packets.filter((p) => p.type === "order"),
        sockets: (group["sockets"] as AdjSocket[] | undefined) ?? [],
      };
    })
    .sort((a, b) => a.name.localeCompare(b.name));
}
