import { describe, expect, it } from "vitest";
import type { ChatMessage } from "../protocol/types";
import { composeInput, contextPercent, failedExitLine, level, mergeChat, modelInfo, reasonLabel, resetLabel, tokens } from "./agent";

const msg = (id: string, text = id): ChatMessage => ({ id, role: "assistant", parts: [{ type: "text", text }] });

describe("agent helpers", () => {
  it("shows the reported model, else the one chosen at start", () => {
    expect(modelInfo({})).toBeNull();
    expect(modelInfo({ model: null, launchModel: "" })).toBeNull();
    expect(modelInfo({ launchModel: "model-a" })).toEqual({ label: "model-a", title: "Model: model-a (chosen at start)" });
    expect(modelInfo({ model: "Model A" })).toEqual({ label: "Model A", title: "Model: Model A" });
    expect(modelInfo({ model: "Model A", launchModel: "model-a" })).toEqual({
      label: "Model A",
      title: "Model: Model A (started with model-a)",
    });
    expect(modelInfo({ model: "model-a", launchModel: "model-a" })?.title).toBe("Model: model-a");
  });

  it("merges chat pages and live appends, replacing by id", () => {
    let m = mergeChat([], [msg("3"), msg("4")], "append");
    m = mergeChat(m, [msg("1"), msg("2")], "prepend");
    expect(m.map((x) => x.id)).toEqual(["1", "2", "3", "4"]);
    m = mergeChat(m, [msg("4", "extended"), msg("5")], "append");
    expect(m.map((x) => x.id)).toEqual(["1", "2", "3", "4", "5"]);
    expect((m[3].parts[0] as { text: string }).text).toBe("extended");
    // An overlapping older page does not duplicate.
    m = mergeChat(m, [msg("0"), msg("1")], "prepend");
    expect(m.map((x) => x.id)).toEqual(["0", "1", "2", "3", "4", "5"]);
  });

  it("computes context percent from either field", () => {
    expect(contextPercent({ usedTokens: 50_000, windowTokens: 200_000 })).toBe(25);
    expect(contextPercent({ usedTokens: 1, percent: 140 })).toBe(100);
    expect(contextPercent({ usedTokens: 10 })).toBeNull();
    expect(contextPercent(null)).toBeNull();
  });

  it("levels, labels and formats", () => {
    expect(level(50, 75, 90)).toBe("ok");
    expect(level(80, 75, 90)).toBe("warn");
    expect(level(95, 75, 90)).toBe("crit");
    expect(reasonLabel("permission")).toBe("Wants permission");
    expect(reasonLabel("something_new")).toBe("something new");
    expect(tokens(153_400)).toBe("153k");
    expect(resetLabel(1_000 + 3_600_000, 1_000)).toBe("resets in 1h");
    expect(resetLabel(null, 0)).toBeNull();
  });

  it("composes terminal input, bracketing multi-line text", () => {
    expect(composeInput("hello  \n")).toBe("hello");
    expect(composeInput("a\nb")).toBe("\x1b[200~a\nb\x1b[201~");
    expect(composeInput("   ")).toBe("");
  });
});

describe("failedExitLine", () => {
  it("gives the exit code and the last line printed", () => {
    expect(failedExitLine({ code: 1, output: "starting\n  error: tool is out of date  \n\n" })).toBe(
      "Exited with code 1: error: tool is out of date",
    );
    expect(failedExitLine({ code: 2, output: "" })).toBe("Exited with code 2");
    expect(failedExitLine({ code: 3, output: "x".repeat(200) }, 20)).toBe(`Exited with code 3: ${"x".repeat(19)}…`);
  });
});
