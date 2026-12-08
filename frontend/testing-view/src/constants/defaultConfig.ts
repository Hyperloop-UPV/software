import type { ConfigData } from "../types/common/config";

/** Configuration shown in the settings form without Electron (development
 * in a browser), where there is no config.json to read or write. Every
 * field left out is shown with the backend's default. */
export const DEFAULT_CONFIG: ConfigData = {
  tcp: {
    boards: ["BCU", "BMSL", "HVSCU", "HVSCU-Cabinet", "LCU", "PCU", "VCU"],
  },
};
