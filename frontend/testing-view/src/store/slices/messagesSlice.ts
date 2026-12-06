import type { StateCreator } from "zustand";
import { config } from "../../../config";
import type { Message } from "../../types/data/message";
import type { ProtectionUpdate } from "../../types/data/protection";
import type { Store } from "../store";

/** The low 13 bits of a protection id are the id of the measurement it watches. */
const MEASUREMENT_ID_MASK = 0x1fff;

export interface MessagesSlice {
  messages: Message[];
  addMessage: (message: Message) => void;
  /**
   * Last protection received for each measurement, by the measurement's numeric ADJ id.\
   * Those measurements are highlighted until the messages are cleared.
   */
  activeProtections: Record<number, ProtectionUpdate>;
  addProtection: (protection: ProtectionUpdate) => void;
  /** Clears the messages and the active protections */
  clearMessages: () => void;
}

export const createMessagesSlice: StateCreator<Store, [], [], MessagesSlice> = (
  set,
) => ({
  messages: [],
  addMessage: (message) =>
    set((state) => ({
      messages: [message, ...state.messages].slice(
        0,
        config.MAX_MESSAGES_COUNT,
      ),
    })),
  activeProtections: {},
  addProtection: (protection) =>
    set((state) => ({
      activeProtections: {
        ...state.activeProtections,
        [protection.id & MEASUREMENT_ID_MASK]: protection,
      },
    })),
  clearMessages: () => set({ messages: [], activeProtections: {} }),
});
