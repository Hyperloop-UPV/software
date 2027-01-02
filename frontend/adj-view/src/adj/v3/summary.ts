import { summarizeBoards } from "../v2/summary";
import { normalizeBoards } from "./normalize";
import type { AdjArchiveV3 } from "./types";

export function summarizeV3(data: AdjArchiveV3) {
  return summarizeBoards(normalizeBoards(data));
}
