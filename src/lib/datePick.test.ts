import { describe, expect, it } from "vitest";
import { fromPickerValue, pickerKind, toPickerValue } from "./datePick";

describe("datePick", () => {
  it("chooses a picker from the declared type", () => {
    expect(pickerKind("DATE")).toBe("date");
    expect(pickerKind("timestamp with time zone")).toBe("datetime");
    expect(pickerKind("DATETIME")).toBe("datetime");
    expect(pickerKind("time")).toBe("time");
    expect(pickerKind("varchar(20)")).toBeNull();
    expect(pickerKind("")).toBeNull();
  });
  it("turns stored text into picker values, or null when it cannot", () => {
    expect(toPickerValue("2024-03-05", "date")).toBe("2024-03-05");
    expect(toPickerValue("2024-03-05 10:20:30.123+02", "date")).toBe("2024-03-05");
    expect(toPickerValue("2024-03-05 10:20", "datetime")).toBe("2024-03-05T10:20:00");
    expect(toPickerValue("2024-03-05T10:20:30Z", "datetime")).toBe("2024-03-05T10:20:30");
    expect(toPickerValue("10:20", "time")).toBe("10:20:00");
    expect(toPickerValue("", "date")).toBe("");
    expect(toPickerValue("yesterday", "date")).toBeNull();
    expect(toPickerValue("05/03/2024", "date")).toBeNull();
  });
  it("keeps the original text when nothing changed, and its zone when it did", () => {
    const original = "2024-03-05 10:20:30.123+02";
    expect(fromPickerValue("2024-03-05T10:20:30", "datetime", original)).toBe(original);
    expect(fromPickerValue("2024-03-06T11:00:00", "datetime", original)).toBe("2024-03-06 11:00:00+02");
    expect(fromPickerValue("2024-03-06T11:00:00", "datetime", "")).toBe("2024-03-06 11:00:00");
    expect(fromPickerValue("2024-03-06", "date", "2024-03-05")).toBe("2024-03-06");
    expect(fromPickerValue("", "date", "2024-03-05")).toBe("");
  });
});
