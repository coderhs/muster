// Telling whether a newer Muster has been released.

/** A version as numbers (`v0.1.8` → [0, 1, 8]), or null for anything else, prereleases included. */
export function parseVersion(v: string | null | undefined): number[] | null {
  const m = /^v?(\d+)\.(\d+)\.(\d+)$/.exec((v ?? "").trim());
  return m ? m.slice(1).map(Number) : null;
}

/** Whether `latest` is a later version than `current`. False when either is not a plain version. */
export function isNewer(latest: string | null | undefined, current: string | null | undefined): boolean {
  const a = parseVersion(latest);
  const b = parseVersion(current);
  if (!a || !b) return false;
  for (let i = 0; i < 3; i++) if (a[i] !== b[i]) return a[i] > b[i];
  return false;
}

export const DAY_MS = 24 * 60 * 60 * 1000;

/** Whether a check last made at `checkedAt` (ms) is due again at `now`: once a day. */
export function checkDue(checkedAt: number | null | undefined, now: number, every = DAY_MS): boolean {
  if (!checkedAt || !Number.isFinite(checkedAt)) return true;
  // A clock set back would otherwise put the next check off until it catches up.
  return now - checkedAt >= every || now < checkedAt;
}
