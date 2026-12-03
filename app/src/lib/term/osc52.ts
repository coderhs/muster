// OSC 52, "set the clipboard": `ESC ] 52 ; <targets> ; <base64> BEL`. tmux sends it when
// the user copies text in a card's terminal (a mouse drag). Programs in a card can send
// it only when the user allowed that in Settings; tmux drops theirs otherwise.

/** At most this much text is put on the clipboard. */
const MAX_TEXT = 1 << 20;

/**
 * The text an OSC 52 payload (what follows `52;`) asks to put on the clipboard, or
 * null for a query (`?`), an empty payload or one that is not valid base64 UTF-8.
 */
export function osc52Text(data: string): string | null {
  const i = data.indexOf(";");
  if (i < 0) return null;
  const b64 = data.slice(i + 1).trim();
  if (!b64 || b64 === "?" || b64.length > (MAX_TEXT * 4) / 3 + 4) return null;
  try {
    const bin = atob(b64);
    const bytes = Uint8Array.from(bin, (c) => c.charCodeAt(0));
    const text = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
    return text || null;
  } catch {
    return null;
  }
}
