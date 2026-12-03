import { describe, expect, it } from "vitest";
import { osc52Text } from "./osc52";

const b64 = (s: string) => btoa(String.fromCharCode(...new TextEncoder().encode(s)));

describe("osc52Text", () => {
  it("decodes the text to copy", () => {
    expect(osc52Text(`c;${b64("hello world")}`)).toBe("hello world");
    expect(osc52Text(`;${b64("no target")}`)).toBe("no target");
    expect(osc52Text(`c;${b64("naïve — ✓\nsecond line")}`)).toBe("naïve — ✓\nsecond line");
  });

  it("ignores queries, empty and broken payloads", () => {
    expect(osc52Text("c;?")).toBeNull();
    expect(osc52Text("c;")).toBeNull();
    expect(osc52Text("no separator")).toBeNull();
    expect(osc52Text("c;!!not base64!!")).toBeNull();
    // Valid base64 that is not UTF-8.
    expect(osc52Text("c;/w==")).toBeNull();
  });
});
