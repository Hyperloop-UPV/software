import { describe, expect, it } from "vitest";
import {
  typeBadgeClasses,
  getTypeBadgeClass,
} from "@hyperloopupv/frontend-kit/lib";
import type { FilterScope } from "../features/filtering/types/filters";
import type { MessageTimestamp } from "../types/data/message";
import {
  canAddSeriesToChart,
  createEmptyFilter,
  createFullFilter,
  formatName,
  formatTimestamp,
  formatVariableValue,
  getCatalogKey,
  getMeasurementAliases,
  keyMeasurementsByAlias,
  backendMessageToMessage,
  describeCondition,
  describeProtectionPayload,
  formatMeasuredValue,
  messageCategory,
  protectionToMessage,
} from "./utils";

describe("getCatalogKey", () => {
  it("should return the correct catalog key", () => {
    expect(getCatalogKey("commands")).toBe("commandsCatalog");
    expect(getCatalogKey("telemetry")).toBe("telemetryCatalog");
    expect(getCatalogKey("logs")).toBe("telemetryCatalog");
  });

  it("should return null for an invalid scope", () => {
    expect(getCatalogKey(null as unknown as FilterScope)).toBeNull();
    expect(getCatalogKey("invalid" as FilterScope)).toBeNull();
  });
});

describe("formatTimestamp", () => {
  it("should return the correct formatted timestamp", () => {
    expect(
      formatTimestamp({
        day: 1,
        month: 1,
        year: 2021,
        hour: 12,
        minute: 30,
        second: 0,
      }),
    ).toBe("12:30:00");
  });

  it("should handle correctly null values", () => {
    expect(formatTimestamp(null as unknown as MessageTimestamp)).toBe(
      "00:00:00",
    );
  });
});

describe("formatName", () => {
  it("should return the correct formatted name", () => {
    expect(formatName("connection")).toBe("Connection");
    expect(formatName("latency")).toBe("Latency");
    expect(formatName("packet")).toBe("Packet");
    expect(formatName("calibration")).toBe("Calibration");
  });

  it("should correctly remove parentheses", () => {
    expect(formatName("connection (test)")).toBe("Connection Test");
    expect(formatName("(test) latency")).toBe("Test Latency");
    expect(formatName("packet (test) pwm")).toBe("Packet Test PWM");
    expect(formatName("(test) calibration (dclv test)")).toBe(
      "Test Calibration DCLV Test",
    );
  });

  it("should correctly remove common board prefixes", () => {
    expect(formatName("bcu_connection")).toBe("Connection");
    expect(formatName("pcu_latency")).toBe("Latency");
    expect(formatName("lcu_packet")).toBe("Packet");
    expect(formatName("hvscu_calibration")).toBe("Calibration");
    expect(formatName("hvscu_cabinet_calibration")).toBe("Calibration");
  });

  it("should correctly handle acronyms", () => {
    expect(formatName("SOC_connection")).toBe("SOC Connection");
    expect(formatName("SOH_latency")).toBe("SOH Latency");
    expect(formatName("CAN_packet")).toBe("CAN Packet");
    expect(formatName("HV_calibration")).toBe("HV Calibration");
    expect(formatName("DC_calibration Pfm")).toBe("DC Calibration PFM");
    expect(formatName("DC-DC_calibration")).toBe("DC-DC Calibration");
  });

  it("should correctly handle words with multiple spaces", () => {
    expect(formatName("connection  test")).toBe("Connection Test");
    expect(formatName("latency  test")).toBe("Latency Test");
    expect(formatName("packet   test")).toBe("Packet Test");
    expect(formatName("calibration     test pfM")).toBe("Calibration Test PFM");
  });
});

describe("getTypeBadgeClass", () => {
  it("should return the correct badge class", () => {
    expect(getTypeBadgeClass("float")).toBe(typeBadgeClasses.float);
    expect(getTypeBadgeClass("integer")).toBe(typeBadgeClasses.integer);
    expect(getTypeBadgeClass("uint8")).toBe(typeBadgeClasses.uint);
    expect(getTypeBadgeClass("enum")).toBe(typeBadgeClasses.enum);
    expect(getTypeBadgeClass("string")).toBe(typeBadgeClasses.enum);
    expect(getTypeBadgeClass("boolean")).toBe(typeBadgeClasses.boolean);
  });

  it("should return the correct badge class for an unknown type", () => {
    expect(getTypeBadgeClass("unknown")).toBe(typeBadgeClasses.unknown);
  });
});

describe("canAddSeriesToChart", () => {
  it("should allow adding a numeric series to an empty chart", () => {
    expect(canAddSeriesToChart([], false)).toBe(true);
  });

  it("should allow adding an enum series to an empty chart", () => {
    expect(canAddSeriesToChart([], true)).toBe(true);
  });

  it("should prevent adding an enum series to a chart with existing series", () => {
    expect(canAddSeriesToChart([{}], true)).toBe(false);
    expect(canAddSeriesToChart([{ enumOptions: ["A", "B"] }], true)).toBe(
      false,
    );
  });

  it("should prevent adding a numeric series to a chart with an enum series", () => {
    expect(canAddSeriesToChart([{ enumOptions: ["A", "B"] }], false)).toBe(
      false,
    );
  });

  it("should allow adding a numeric series to a chart with existing numeric series", () => {
    expect(canAddSeriesToChart([{}], false)).toBe(true);
    expect(canAddSeriesToChart([{}, {}], false)).toBe(true);
  });
});

describe("formatVariableValue", () => {
  it("should return '—' for null or undefined", () => {
    expect(formatVariableValue(null)).toBe("—");
    expect(formatVariableValue(undefined)).toBe("—");
  });

  it("should return enum label by string value", () => {
    expect(formatVariableValue("Running", ["Idle", "Running", "Fault"])).toBe(
      "Running",
    );
  });

  it("should return enum label by numeric index", () => {
    expect(formatVariableValue(1, ["Idle", "Running", "Fault"])).toBe(
      "Running",
    );
  });

  it("should return raw string if index is out of bounds", () => {
    expect(formatVariableValue(5, ["Idle", "Running"])).toBe("5");
  });

  it("should format booleans as 0/1", () => {
    expect(formatVariableValue(true)).toBe("1");
    expect(formatVariableValue(false)).toBe("0");
  });

  it("should format numbers with 2 decimal places", () => {
    expect(formatVariableValue(3.14159)).toBe("3.14");
    expect(formatVariableValue(42)).toBe("42.00");
  });

  it("should format object with last/average using last", () => {
    expect(formatVariableValue({ last: 1.5, average: 1.2 })).toBe("1.50");
  });
});

describe("emptyFilter", () => {
  it("should return the correct empty filter", () => {
    const boards = [
      "BCU",
      "PCU",
      "LCU",
      "HVSCU",
      "HVSCU-Cabinet",
      "BMSL",
      "VCU",
    ];

    expect(createEmptyFilter(boards)).toStrictEqual({
      BCU: [],
      PCU: [],
      LCU: [],
      HVSCU: [],
      "HVSCU-Cabinet": [],
      BMSL: [],
      VCU: [],
    });
  });
});

describe("fullFilter", () => {
  it("should return the correct full filter", () => {
    const testItem1 = { id: 1, name: "board-1", label: "Board 1" };
    const testItem2 = { id: 2, name: "board-2", label: "Board 2" };
    const testItem3 = { id: 3, name: "board-3", label: "Board 3" };

    const testDataSource = {
      BCU: [testItem1],
      PCU: [testItem2],
      LCU: [testItem3],
      HVSCU: [testItem1, testItem3],
      "HVSCU-Cabinet": [testItem1, testItem2],
      BMSL: [testItem2, testItem3],
      VCU: [],
    };

    const boards = [
      "BCU",
      "PCU",
      "LCU",
      "HVSCU",
      "HVSCU-Cabinet",
      "BMSL",
      "VCU",
    ];

    expect(createFullFilter(testDataSource, boards)).toStrictEqual({
      BCU: [1],
      PCU: [2],
      LCU: [3],
      HVSCU: [1, 3],
      "HVSCU-Cabinet": [1, 2],
      BMSL: [2, 3],
      VCU: [],
    });
  });
});

describe("protectionToMessage", () => {
  const telemetryCatalog = {
    LCU: [
      {
        id: 936,
        name: "Temperatures",
        label: "Temperatures",
        type: "data",
        measurements: [
          {
            id: 3000,
            alias: "temperature_1",
            name: "Motor temperature",
            display_units: "ºC",
            type: "float32",
          },
        ],
      },
    ],
  };
  const timestamp = {
    hour: 12,
    minute: 30,
    second: 6,
    day: 24,
    month: 11,
    year: 2026,
  };

  it("takes severity and condition from the catalog, and board and name from the measurement", () => {
    const message = protectionToMessage(
      { id: 11192, value: 105.5, timestamp },
      [
        {
          id: 11192,
          name: "LCU_temperature_1_protection_1",
          board_id: 1,
          measurement_id: 3000,
          type: { type: "range", min: 0, max: 100 },
          severity: "fault",
          time: "500ms",
        },
      ],
      telemetryCatalog,
    );

    expect(message).toMatchObject({
      kind: "fault",
      board: "LCU",
      name: "Motor temperature",
      payload: "Value: 105.5 (outside 0 to 100 for 500ms)",
      timestamp,
    });
  });

  it("still shows a protection missing from the catalogs, saying which one it is", () => {
    // As the backend's ws_test example sends it: protection 1 of measurement 512, no ADJ
    expect(
      protectionToMessage(
        { id: (1 << 13) | 512, value: 45.990659922974814, timestamp },
        [],
        {},
      ),
    ).toMatchObject({
      kind: "fault",
      board: "Unknown",
      name: "Protection 8704",
      payload: "Value: 45.99\nNot in the ADJ: protection 1 of measurement 512",
    });
  });

  it("shows boolean and enum values as they are", () => {
    expect(
      protectionToMessage({ id: 8193, value: true, timestamp }, [], {}).payload,
    ).toMatch(/^Value: true\n/);
    expect(
      protectionToMessage({ id: 8193, value: "Fault", timestamp }, [], {})
        .payload,
    ).toMatch(/^Value: Fault\n/);
  });
});

describe("formatMeasuredValue", () => {
  it("rounds numbers to 2 decimals like the telemetry panel", () => {
    expect(formatMeasuredValue(45.990659922974814)).toBe("45.99");
    expect(formatMeasuredValue(105.5)).toBe("105.5");
    expect(formatMeasuredValue(3)).toBe("3");
  });

  it("keeps 2 significant digits of small numbers", () => {
    expect(formatMeasuredValue(0.0012345)).toBe("0.0012");
  });

  it("shows booleans and enum variants as they are", () => {
    expect(formatMeasuredValue(true)).toBe("true");
    expect(formatMeasuredValue("Operational")).toBe("Operational");
  });
});

describe("describeCondition", () => {
  it("drops the float noise of a limit", () => {
    expect(
      describeCondition({ type: "above", limit: 0.30000001192092896 }),
    ).toBe("above 0.3");
  });
});

describe("describeProtectionPayload", () => {
  it("shows the value, rounded, and the limits of each condition", () => {
    expect(
      describeProtectionPayload({
        kind: "UPPER_BOUND",
        data: { bound: 70, value: 50.514698782752994 },
      }),
    ).toBe("Value: 50.51 (Limit: 70)");
    expect(
      describeProtectionPayload({
        kind: "LOWER_BOUND",
        data: { bound: 10, value: 9.5 },
      }),
    ).toBe("Value: 9.5 (Limit: 10)");
    expect(
      describeProtectionPayload({
        kind: "OUT_OF_BOUNDS",
        data: { bounds: [0, 100], value: 105.5 },
      }),
    ).toBe("Value: 105.5 (Bounds: [0, 100])");
    expect(
      describeProtectionPayload({ kind: "EQUALS", data: { value: 1 } }),
    ).toBe("Value: 1");
    expect(
      describeProtectionPayload({
        kind: "NOT_EQUALS",
        data: { want: 1, value: 0 },
      }),
    ).toBe("Value: 0 (Expected: 1)");
    expect(
      describeProtectionPayload({
        kind: "TIME_ACCUMULATION",
        data: { value: 80.123, bound: 75, timelimit: 2 },
      }),
    ).toBe("Value: 80.12 (Limit: 75 for 2 s)");
  });

  it("shows the text of error handlers and warnings", () => {
    expect(
      describeProtectionPayload({ kind: "WARNING", data: "Low battery" }),
    ).toBe("Low battery");
  });

  it("falls back to the raw data of a condition it doesn't know", () => {
    expect(
      describeProtectionPayload({
        kind: "SOMETHING_NEW",
        data: { value: 1 },
      } as never),
    ).toBe('{"value":1}');
  });
});

describe("messageCategory", () => {
  const message = {
    kind: "warning" as const,
    board: "VCU",
    name: "Fake protection message",
    timestamp: {
      second: 1,
      minute: 2,
      hour: 18,
      day: 4,
      month: 12,
      year: 2026,
    },
  };

  it("treats a message with a protection condition as payload as a protection", () => {
    expect(
      messageCategory({
        ...message,
        payload: { kind: "UPPER_BOUND", data: { bound: 70, value: 71 } },
      }),
    ).toBe("protection");
  });

  it("treats a warning, which only carries a text, as a message", () => {
    expect(
      messageCategory({
        ...message,
        payload: { kind: "WARNING", data: "Low battery" },
      }),
    ).toBe("message");
  });

  it("treats a message with text as payload as a message", () => {
    expect(messageCategory({ ...message, payload: "Text payload" })).toBe(
      "message",
    );
  });
});

describe("keyMeasurementsByAlias", () => {
  const telemetryCatalog = {
    LCU: [
      {
        id: 936,
        name: "Temperatures",
        label: "Temperatures",
        type: "data",
        measurements: [
          {
            id: 3000,
            alias: "temperature_1",
            name: "Motor temperature",
            display_units: "ºC",
            type: "float32",
          },
        ],
      },
    ],
  };
  const aliases = getMeasurementAliases(telemetryCatalog);

  it("keys measurements by alias and keeps ids missing from the catalog", () => {
    expect(
      keyMeasurementsByAlias(
        {
          936: {
            id: 936,
            count: 124,
            cycleTime: 100000000,
            measurementUpdates: {
              "3000": { last: 35.5, average: 35 },
              "3999": true,
            },
          },
        },
        aliases,
      ),
    ).toEqual({
      936: {
        id: 936,
        count: 124,
        cycleTime: 100000000,
        measurementUpdates: {
          temperature_1: { last: 35.5, average: 35 },
          "3999": true,
        },
      },
    });
  });
});

describe("backendMessageToMessage", () => {
  const timestamp = {
    second: 6,
    minute: 30,
    hour: 12,
    day: 24,
    month: 11,
    year: 2026,
  };

  it("shows the text as title and payload, and the board it concerns", () => {
    expect(
      backendMessageToMessage({
        kind: "fault",
        board: "HVSCU",
        text: "HVSCU: could not send the keep-alive",
        timestamp,
      }),
    ).toEqual({
      kind: "fault",
      board: "HVSCU",
      name: "HVSCU: could not send the keep-alive",
      payload: "HVSCU: could not send the keep-alive",
      timestamp,
    });
  });

  it("uses Backend as board when it concerns no single board", () => {
    expect(
      backendMessageToMessage({
        kind: "info",
        board: null,
        text: "Started",
        timestamp,
      }).board,
    ).toBe("Backend");
  });
});
