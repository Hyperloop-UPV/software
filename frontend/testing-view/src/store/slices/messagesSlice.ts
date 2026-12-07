import type { StateCreator } from "zustand";
import { config } from "../../../config";
import type { Message } from "../../types/data/message";
import type { Store } from "../store";

export interface MessagesSlice {
  messages: Message[];
  addMessage: (message: Message) => void;
  clearMessages: () => void;
}

const demoTimestamp = {
  counter: 0,
  hour: 12,
  minute: 0,
  second: 0,
  day: 1,
  month: 1,
  year: 2026,
};

const demoMessages: Message[] = [
  {
    id: "demo-protection",
    category: "protection",
    kind: "warning",
    board: "LCU",
    name: "[TEST] Height limit exceeded during the suspension validation sequence while the vehicle is waiting for authorization to continue",
    payload: { kind: "UPPER_BOUND", data: { bound: 25, value: 27 } },
    timestamp: demoTimestamp,
  },
  {
    id: "demo-message",
    category: "message",
    kind: "warning",
    board: "PCU",
    name: "[TEST] PCU board notice received while the pre-charge routine is active and the high-voltage bus is being stabilized",
    payload: {
      kind: "WARNING",
      data: "The PCU reports that the pre-charge contactor has not reached its expected state yet. The controller will retry the operation and keep monitoring the voltage difference before escalating this warning. During this interval, new propulsion commands remain blocked and the system records the contactor feedback, pack voltage, bus voltage, and retry counter for later diagnosis. If the voltage difference does not fall below the configured threshold before the retry window expires, the safety controller will open the contactors, publish a protection fault, and request operator intervention.",
    },
    timestamp: demoTimestamp,
  },
  {
    id: "demo-backend",
    category: "backend",
    kind: "info",
    board: "backend",
    name: "[TEST] Backend transport, telemetry, logging, and message-broker service status notification",
    payload:
      "The backend has received the notification and is still connected to the telemetry broker. This longer example is intended to verify that expanded message content wraps correctly without affecting the message list layout. The transport service continues to receive packets from the configured boards, the logger is available to persist telemetry and protection records, and the WebSocket broker has active subscribers. No recovery action is required at this time, but the connection state will be checked again after the next heartbeat interval. Operators can use this entry to confirm that a long backend message remains readable, selectable, and contained inside its expanded card without overflowing the sidebar or obscuring the surrounding notifications.",
    timestamp: demoTimestamp,
  },
];

export const createMessagesSlice: StateCreator<Store, [], [], MessagesSlice> = (
  set,
) => ({
  messages: demoMessages,
  addMessage: (message) =>
    set((state) => ({
      messages: [message, ...state.messages].slice(
        0,
        config.MAX_MESSAGES_COUNT,
      ),
    })),
  clearMessages: () => set({ messages: [] }),
});
