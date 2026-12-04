// Whether a newer Muster is out. The desktop app asks GitHub for the latest release at
// most once a day; nothing about the user or their boards goes with the request. It
// says so quietly (a small chip in the toolbar, details in Settings), never in a popup,
// and one version can be skipped so the chip stays away until the next one.
import { checkDue, isNewer, parseVersion } from "../ui/update";

export const REPO_URL = "https://github.com/coderhs/muster";
const LATEST_API = "https://api.github.com/repos/coderhs/muster/releases/latest";

const ENABLED_KEY = "muster.update.check"; // "0" when turned off
const LATEST_KEY = "muster.update.latest"; // the last answer, so a restart does not ask again
const SKIP_KEY = "muster.update.skip"; // a version the user does not want to hear about

/** How often the running app looks whether a check is due. The check itself is daily. */
const TICK_MS = 60 * 60 * 1000;

type Latest = { version: string; url: string; checkedAt: number };

function remember(key: string, v: string | null) {
  try {
    if (v) localStorage.setItem(key, v);
    else localStorage.removeItem(key);
  } catch {
    /* ignore */
  }
}
function recall(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function loadLatest(): Latest | null {
  try {
    const v = JSON.parse(recall(LATEST_KEY) ?? "null");
    return v && typeof v.version === "string" && typeof v.url === "string" && typeof v.checkedAt === "number" ? v : null;
  } catch {
    return null;
  }
}

class Updates {
  /** This app's version; null until started (and always in a browser client). */
  current = $state<string | null>(null);
  latest = $state<Latest | null>(loadLatest());
  enabled = $state(recall(ENABLED_KEY) !== "0");
  skipped = $state<string | null>(recall(SKIP_KEY));
  checking = $state(false);
  failed = $state(false);
  /** Settings should scroll to its About section once (opened from the toolbar chip). */
  reveal = $state(false);
  private timer: ReturnType<typeof setInterval> | null = null;

  /** The newer release, when there is one. */
  get available(): Latest | null {
    const l = this.latest;
    return this.enabled && l && isNewer(l.version, this.current) ? l : null;
  }

  /** The toolbar chip shows: a newer release the user has not skipped. */
  get nudge(): Latest | null {
    const a = this.available;
    return a && a.version !== this.skipped ? a : null;
  }

  start(current: string) {
    if (this.timer || !parseVersion(current)) return;
    this.current = current;
    void this.check();
    this.timer = setInterval(() => void this.check(), TICK_MS);
  }

  /** Asks GitHub when a check is due, or now with `force`. */
  async check(force = false) {
    if (!this.enabled || this.checking) return;
    if (!force && !checkDue(this.latest?.checkedAt, Date.now())) return;
    this.checking = true;
    try {
      const res = await fetch(LATEST_API, { headers: { Accept: "application/vnd.github+json" } });
      if (!res.ok) throw new Error(String(res.status));
      const body = (await res.json()) as { tag_name?: string; html_url?: string };
      const version = (body.tag_name ?? "").replace(/^v/, "");
      if (!parseVersion(version)) throw new Error("no version");
      this.latest = { version, url: body.html_url || `${REPO_URL}/releases/tag/v${version}`, checkedAt: Date.now() };
      remember(LATEST_KEY, JSON.stringify(this.latest));
      this.failed = false;
    } catch {
      // Offline or rate-limited: try again at the next hourly tick, and say nothing.
      this.failed = true;
    } finally {
      this.checking = false;
    }
  }

  setEnabled(v: boolean) {
    this.enabled = v;
    remember(ENABLED_KEY, v ? null : "0");
    if (v) void this.check();
  }

  skip() {
    const a = this.available;
    if (!a) return;
    this.skipped = a.version;
    remember(SKIP_KEY, a.version);
  }
}

export const updates = new Updates();
