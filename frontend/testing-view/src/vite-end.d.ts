/// <reference types="vite/client" />

import type { CloudLogsAPI } from "@hyperloopupv/frontend-kit/core";
import type { ConfigData } from "./types/common/config";

interface ElectronAPI {
  cloudLogs?: CloudLogsAPI;
  saveConfig: (config: ConfigData) => Promise<boolean>;
  getConfig: () => Promise<ConfigData>;
  importConfig: () => Promise<void>;
  selectFolder: () => Promise<string>;
  openFolder: (path: string) => Promise<void>;
  restartBackend: () => Promise<void>;
  flushStorage: () => Promise<void>;
  /** The boards of an ADJ branch, or of the downloaded ADJ without one. */
  getAdjBoards: (branch?: string) => Promise<string[]>;
  /** Returns a function that stops listening. */
  onRestarting: (callback: () => void) => () => void;
}

declare global {
  interface Window {
    electronAPI?: ElectronAPI;
  }
}

export {};
