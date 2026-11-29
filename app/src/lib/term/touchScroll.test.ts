import { describe, expect, it } from "vitest";
import { flickVelocity } from "./touchScroll";

describe("flickVelocity", () => {
  it("is zero without enough samples", () => {
    expect(flickVelocity([])).toBe(0);
    expect(flickVelocity([{ y: 10, t: 0 }])).toBe(0);
  });

  it("measures px per ms, signed by direction", () => {
    expect(flickVelocity([{ y: 0, t: 0 }, { y: 50, t: 50 }])).toBe(1);
    expect(flickVelocity([{ y: 50, t: 0 }, { y: 0, t: 25 }])).toBe(-2);
  });

  it("uses only the last 100 ms, so a pause before lifting stops the glide", () => {
    const samples = [
      { y: 0, t: 0 },
      { y: 300, t: 100 },
      { y: 300, t: 250 },
      { y: 300, t: 300 },
    ];
    expect(flickVelocity(samples)).toBe(0);
  });

  it("is zero when samples share a timestamp", () => {
    expect(flickVelocity([{ y: 0, t: 5 }, { y: 40, t: 5 }])).toBe(0);
  });
});
