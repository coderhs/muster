import { describe, expect, it } from "vitest";
import { checkDue, DAY_MS, isNewer, parseVersion } from "./update";

describe("parseVersion", () => {
  it("reads plain versions, with or without a v", () => {
    expect(parseVersion("v1.2.3")).toEqual([1, 2, 3]);
    expect(parseVersion("10.0.20")).toEqual([10, 0, 20]);
  });

  it("refuses prereleases and anything else", () => {
    expect(parseVersion("v1.2.3-rc.1")).toBeNull();
    expect(parseVersion("1.2")).toBeNull();
    expect(parseVersion("")).toBeNull();
    expect(parseVersion(null)).toBeNull();
  });
});

describe("isNewer", () => {
  it("compares each part as a number", () => {
    expect(isNewer("v1.2.10", "1.2.9")).toBe(true);
    expect(isNewer("v2.0.0", "1.9.9")).toBe(true);
    expect(isNewer("v1.2.3", "1.2.3")).toBe(false);
    expect(isNewer("v1.2.3", "1.3.0")).toBe(false);
  });

  it("is false when a version cannot be read", () => {
    expect(isNewer("nightly", "1.0.0")).toBe(false);
    expect(isNewer("v1.0.0", undefined)).toBe(false);
  });
});

describe("checkDue", () => {
  const now = 1_000 * DAY_MS;
  it("is due once a day, or when never checked", () => {
    expect(checkDue(null, now)).toBe(true);
    expect(checkDue(now - DAY_MS, now)).toBe(true);
    expect(checkDue(now - DAY_MS + 1, now)).toBe(false);
  });

  it("is due when the clock went back past the last check", () => {
    expect(checkDue(now + 5, now)).toBe(true);
  });
});
