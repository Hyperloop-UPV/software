import type { SettingsSection } from "../types/common/settings";
import type { BoardName } from "../types/data/board";

/**
 * The settings form, generated from this schema: the fields of the
 * backend's config.json (`backend/crates/station/src/config/README.md`).
 * Every `default` is the backend's own, which `config.json` holds too; a
 * test checks they stay equal. `http.address` is left out on purpose: the
 * frontends always connect to 127.0.0.1:4000.
 */
export const getSettingsSchema = (boards: BoardName[]): SettingsSection[] => [
  {
    title: "Boards",
    description:
      "The backend opens a TCP connection (orders, heartbeat) to each checked board. Every board's UDP data is received either way.",
    defaultOpen: true,
    fields: [
      {
        label: "TCP boards",
        path: "tcp.boards",
        type: "multi-checkbox",
        options: boards,
      },
    ],
  },
  {
    title: "TCP",
    description: "How the backend connects to the boards.",
    fields: [
      {
        label: "Connect timeout (ms)",
        path: "tcp.connect_timeout_ms",
        type: "number",
        default: 1000,
        description: "Bound on each connection attempt.",
      },
      {
        label: "Backoff min (ms)",
        path: "tcp.backoff_min_ms",
        type: "number",
        default: 100,
        description: "First wait between connection attempts.",
      },
      {
        label: "Backoff max (ms)",
        path: "tcp.backoff_max_ms",
        type: "number",
        default: 5000,
        description:
          "Longest wait: each failed attempt doubles the wait up to this.",
      },
      {
        label: "Heartbeat (ms)",
        path: "tcp.heartbeat_ms",
        type: "number",
        default: 50,
        description:
          "Period of the application heartbeat sent to each board. 0 turns it off.",
      },
      {
        label: "Write timeout (ms)",
        path: "tcp.write_timeout_ms",
        type: "number",
        default: 2000,
        description: "Bound on writing an order, or the fault, to a board.",
      },
      {
        label: "Enable OS TCP keep-alive",
        path: "tcp.os_keep_alive.enable",
        type: "boolean",
        default: true,
        description:
          "Enable OS TCP keep-alive with the settings below. Runs independently of the application heartbeat.",
      },
      {
        label: "Keep-alive idle time (s)",
        path: "tcp.os_keep_alive.time_s",
        type: "number",
        default: 3,
        min: 1,
        description: "Idle time before the first TCP keep-alive probe.",
      },
      {
        label: "Keep-alive interval (s)",
        path: "tcp.os_keep_alive.interval_s",
        type: "number",
        default: 5,
        min: 1,
        description: "Interval between unanswered TCP keep-alive probes.",
      },
      {
        label: "Keep-alive retries",
        path: "tcp.os_keep_alive.retries",
        type: "number",
        default: 2,
        min: 1,
        description: "Unanswered probes before the connection is considered lost.",
      },
    ],
  },
  {
    title: "Logging",
    description: "Recordings started from the logger.",
    fields: [
      {
        label: "Time unit",
        path: "logging.time_unit",
        type: "select",
        options: ["ns", "us", "ms", "s"],
        default: "us",
        description: "Unit of the instants in the CSV files.",
      },
      {
        label: "Logging path",
        path: "logging.logging_path",
        type: "path",
        default: ".",
        description:
          "Folder that gets logger/<backend start>/. A relative path is relative to the folder of config.json.",
      },
      {
        label: "Flush interval (ms)",
        path: "logging.flush_interval_ms",
        type: "number",
        default: 250,
        min: 1,
        description: "Longest time between writes to disk while recording.",
      },
      {
        label: "Flush bytes",
        path: "logging.flush_bytes",
        type: "number",
        default: 65536,
        min: 1,
        description: "Bytes buffered for one file before it is written.",
      },
    ],
  },
  {
    title: "Frontend",
    description: "The connection with these windows.",
    fields: [
      {
        label: "Heartbeat timeout (ms)",
        path: "websocket.heartbeat_timeout_ms",
        type: "number",
        default: 5000,
        description:
          "Longest time without a message from any window. After it, the backend sends the fault and stops.",
      },
    ],
  },
  {
    title: "Network",
    fields: [
      {
        label: "UDP receive buffer (bytes)",
        path: "udp.recv_buffer",
        type: "number",
        default: 2097152,
        description:
          "Socket buffer requested for the boards' data. The OS may grant less.",
      },
      {
        label: "UDP timeout (ms)",
        path: "udp.timeout_ms",
        type: "number",
        default: 100,
        min: 80,
        description:
          "Maximum silence per board after its first UDP packet. On timeout, the backend attempts to send the fault and stops.",
      },
      {
        label: "SNTP server",
        path: "sntp",
        type: "boolean",
        default: false,
        description:
          "Serve the time to the boards, on the ADJ's SNTP port (or 8123).",
      },
    ],
  },
  {
    title: "Pipeline",
    fields: [
      {
        label: "Data flush interval (ms)",
        path: "pipeline.data_flush_interval_ms",
        type: "number",
        default: 100,
        description: "How often the telemetry is sent to these windows.",
      },
    ],
  },
  {
    title: "Event",
    description:
      "Limits of a fatal stop, and the sizes of the queues between the backend's modules (0 counts as 1).",
    fields: [
      {
        label: "Fault timeout (ms)",
        path: "event.fault_timeout_ms",
        type: "number",
        default: 2000,
        description: "How long a fatal stop waits for the fault to be sent.",
      },
      {
        label: "Drain timeout (ms)",
        path: "event.drain_timeout_ms",
        type: "number",
        default: 2000,
        description:
          "How long a stop may take to forward the network notifications already queued.",
      },
      {
        label: "Errors queue",
        path: "event.queues.errors",
        type: "number",
        default: 16,
      },
      {
        label: "Notices queue",
        path: "event.queues.notices",
        type: "number",
        default: 16,
      },
      {
        label: "TCP queue",
        path: "event.queues.tcp",
        type: "number",
        default: 1024,
      },
      {
        label: "UDP queue",
        path: "event.queues.udp",
        type: "number",
        default: 8192,
      },
      {
        label: "Logging queue",
        path: "event.queues.logging",
        type: "number",
        default: 8192,
      },
      {
        label: "Pipeline queue",
        path: "event.queues.pipeline",
        type: "number",
        default: 1024,
      },
      {
        label: "Telemetry queue",
        path: "event.queues.pipeline_data",
        type: "number",
        default: 8192,
        description:
          "When it is full, these windows miss data; recordings still get it.",
      },
      {
        label: "Orders queue",
        path: "event.queues.orders",
        type: "number",
        default: 32,
      },
    ],
  },
  {
    title: "Shutdown",
    fields: [
      {
        label: "Shutdown grace (ms)",
        path: "shutdown_grace_ms",
        type: "number",
        default: 5000,
        description:
          "How long a stop waits for each stage to finish (the event loop, then the other modules).",
      },
    ],
  },
];
