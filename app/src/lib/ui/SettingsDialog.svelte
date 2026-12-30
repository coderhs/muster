<script lang="ts">
  import { computer, isMac, isWindows, keyText } from "../os";
  import { onMount } from "svelte";
  import { useApp } from "../state/context";
  import Dialog from "./Dialog.svelte";
  import Select from "./Select.svelte";
  import RemoteAccess from "./RemoteAccess.svelte";
  import { FONT_CHOICES, getTermPrefs, setTermPrefs } from "../term/prefs";
  import type { AppInfo, EditorChoice, EditorPref } from "../connection";
  import { commitWhen, sameBuild } from "./about";
  import { idleChoices } from "./idle";
  import { REPO_URL, updates } from "../state/update.svelte";
  import { agoLabel } from "./time";
  import { tick } from "svelte";

  const app = useApp();
  const s = $derived(app.settings);
  let notify = $state<boolean | null>(null);
  let notifyStatus = $state<string | null>(null);
  let island = $state<{ enabled: boolean; available: boolean } | null>(null);
  let info = $state<AppInfo | null>(null);
  let editors = $state<EditorChoice[] | null>(null);
  let editor = $state<EditorPref | null>(null);
  const daemon = $derived(app.daemonStatus);
  const same = $derived(sameBuild(info?.commit, daemon?.commit));
  let term = $state(getTermPrefs());
  function setTerm(p: Partial<typeof term>) {
    term = { ...term, ...p };
    setTermPrefs(p);
  }
  const fontOptions = $derived(
    FONT_CHOICES.some((f) => f.value === term.fontFamily) ? FONT_CHOICES : [...FONT_CHOICES, { value: term.fontFamily, label: term.fontFamily }],
  );

  onMount(() => {
    app.platform.getNotify?.().then((v) => (notify = v)).catch(() => {});
    app.platform.notifyStatus?.().then((v) => (notifyStatus = v)).catch(() => {});
    app.platform.getIsland?.().then((v) => (island = v)).catch(() => {});
    app.platform.appInfo?.().then((v) => (info = v)).catch(() => {});
    app.platform.listEditors?.().then((v) => (editors = v)).catch(() => {});
    app.platform.getEditor?.().then((v) => (editor = v)).catch(() => {});
    // Opened from the toolbar's "available" chip: show the About section.
    if (updates.reveal) {
      updates.reveal = false;
      void tick().then(() => aboutEl?.scrollIntoView({ block: "start" }));
    }
  });

  let aboutEl = $state<HTMLElement>();

  function openLink(url: string) {
    void app.platform.openUrl(url).catch((e) => app.toast(`Could not open the link: ${e}`));
  }

  async function setEditor(p: Partial<EditorPref>) {
    if (!editor) return;
    editor = { ...editor, ...p };
    await app.platform.setEditor?.(editor).catch((e) => app.toast(`Could not save: ${e}`));
  }

  async function setSilence(n: number) {
    try {
      const { settings } = await app.call("settings.update", { silenceSeconds: Math.max(1, Math.min(600, n)) });
      app.settings = settings;
    } catch {
      /* toast shown */
    }
  }

  async function setDaemon(k: "keepAwake" | "autoRestore" | "clipboardPassthrough" | "anyFilePath", v: boolean) {
    try {
      const { settings } = await app.call("settings.update", { [k]: v });
      app.settings = settings;
    } catch {
      /* toast shown */
    }
  }

  async function setIdleStop(minutes: number) {
    try {
      const { settings } = await app.call("settings.update", { idleStopMinutes: minutes });
      app.settings = settings;
    } catch {
      /* toast shown */
    }
  }

  async function setIsland(v: boolean) {
    if (island) island = { ...island, enabled: v };
    await app.platform.setIsland?.(v).catch((e) => app.toast(`Could not save: ${e}`));
  }

  async function setNotify(v: boolean) {
    notify = v;
    await app.platform.setNotify?.(v).catch((e) => app.toast(`Could not save: ${e}`));
  }
</script>

<Dialog label="Settings" onclose={() => (app.settingsOpen = false)} width={520}>
  <div class="body">
    <h2>Settings</h2>

    <section>
      <div class="label">Daemon</div>
      {#if s}
        <label class="opt">
          <input type="checkbox" checked={s.keepAwake} onchange={(e) => setDaemon("keepAwake", (e.currentTarget as HTMLInputElement).checked)} data-autofocus />
          <span>
            <b>Keep the {computer()} awake while agents are running</b>
            <small>Prevents idle sleep only while a card is running; the display can still sleep. Released on battery below 10%.</small>
          </span>
        </label>
        <label class="opt">
          <input type="checkbox" checked={s.autoRestore} onchange={(e) => setDaemon("autoRestore", (e.currentTarget as HTMLInputElement).checked)} />
          <span>
            <b>Restore interrupted sessions automatically</b>
            <small>After a restart, cards whose sessions were cut off resume on their own instead of showing Restore.</small>
          </span>
        </label>
        {#if s.clipboardPassthrough != null}
          <label class="opt">
            <input type="checkbox" checked={s.clipboardPassthrough} onchange={(e) => setDaemon("clipboardPassthrough", (e.currentTarget as HTMLInputElement).checked)} />
            <span>
              <b>Let programs in cards copy to the {computer()} clipboard</b>
              <small>Lets terminal programs (editors, agents' copy commands) set the clipboard. Off by default: anything running in a card could otherwise replace what you copied.</small>
            </span>
          </label>
        {/if}
        {#if s.idleStopMinutes != null}
          <div class="grid">
            <span>Stop idle sessions</span>
            <div class="stepper">
              <Select
                label="Stop sessions that have been idle for"
                value={String(s.idleStopMinutes)}
                options={idleChoices(s.idleStopMinutes)}
                onchange={(v) => setIdleStop(Number(v))}
              />
              <small>
                {#if s.idleStopMinutes}after sitting idle that long. The card stays and can be resumed.{:else}Idle sessions keep running.{/if}
              </small>
            </div>
          </div>
          {#if s.idleStopMinutes}
            <small>
              A session is left running while it is working or waiting for you, while its card is open, when it has scheduled a job or a
              wake-up, when a command it started is still running, or when its card is set to keep running. Shell cards are never stopped.
            </small>
          {/if}
        {/if}
        {#if s.silenceSeconds != null}
          <div class="grid">
            <span>Idle after</span>
            <div class="stepper">
              <button class="btn small" aria-label="Shorter" onclick={() => setSilence(s.silenceSeconds! - (s.silenceSeconds! > 30 ? 10 : 1))}>−</button>
              <span class="num">{s.silenceSeconds} s</span>
              <button class="btn small" aria-label="Longer" onclick={() => setSilence(s.silenceSeconds! + (s.silenceSeconds! >= 30 ? 10 : 1))}>+</button>
              <small>of terminal silence, for agents without status hooks</small>
            </div>
          </div>
        {/if}
      {:else}
        <p class="muted">Not available from this daemon.</p>
      {/if}
    </section>

    <section>
      <div class="label">Notifications</div>
      {#if app.platform.setNotify && notify !== null}
        <label class="opt">
          <input type="checkbox" checked={notify} onchange={(e) => setNotify((e.currentTarget as HTMLInputElement).checked)} />
          <span>
            <b>Notify when a card needs you or finishes</b>
            <small>Only while the Muster window is not in front {isMac() ? "(also when only the menu-bar item is running)" : isWindows() ? "(also when Muster is only in the tray)" : ""}. Clicking opens the card.</small>
          </span>
        </label>
        {#if notifyStatus === "unavailable" && !isMac()}
          <p class="warn">Notifications need the notify-send command: install libnotify-bin, then restart Muster.</p>
        {:else if notifyStatus === "denied"}
          <p class="warn">macOS is blocking Muster's notifications. Allow them in System Settings → Notifications → Muster.</p>
        {:else if notifyStatus === "unavailable"}
          <p class="warn">Notifications need the app bundle (Muster.app); this copy runs without one.</p>
        {:else if notifyStatus === "unknown"}
          <small>macOS will ask for permission the first time Muster has something to tell you.</small>
        {/if}
      {:else}
        <p class="muted">Notifications come from the desktop app.</p>
      {/if}
      {#if app.platform.setIsland && island && isMac()}
        <label class="opt">
          <input type="checkbox" checked={island.enabled} onchange={(e) => setIsland((e.currentTarget as HTMLInputElement).checked)} />
          <span>
            <b>Show working and finished cards around the notch</b>
            <small>Right of the camera notch: cards that are working (orange), cards that need you (red) and the last three cards that finished (green tick). Point at the strip to see the cards by name. Clicking a name opens that card; a finished card stays until you click it there or it starts working again.</small>
          </span>
        </label>
        {#if !island.available}
          <small>No connected display has a notch, so there is nothing to show right now.</small>
        {/if}
      {/if}
    </section>

    {#if app.platform.kind === "tauri"}
      <RemoteAccess />
    {/if}

    {#if app.platform.kind === "tauri"}
      <section>
        <div class="label">Files</div>
        <small>{keyText("⌘-click")} a path such as <code>src/lib.rs:12</code> in a terminal, or click it in the chat, to see the file at that line.</small>
        {#if editors && editor}
          <div class="grid">
            <span>Open files in</span>
            <Select
              label="Editor for Open in editor"
              value={editor.editor}
              options={editors.map((e) => ({ value: e.id, label: e.label }))}
              onchange={(v) => setEditor({ editor: v })}
            />
          </div>
          {#if editor.editor === "custom"}
            <div class="grid">
              <span>Command</span>
              <input
                class="field"
                value={editor.command}
                placeholder={"nvim +{line} {file}"}
                spellcheck="false"
                onchange={(e) => setEditor({ command: (e.currentTarget as HTMLInputElement).value })}
              />
            </div>
            <small>Run by the shell. <code>{"{file}"}</code> is replaced by the file's path (quoted), <code>{"{line}"}</code> and <code>{"{col}"}</code> by where to go.</small>
          {/if}
        {/if}
        {#if s && s.anyFilePath != null}
          <label class="opt">
            <input type="checkbox" checked={s.anyFilePath} onchange={(e) => setDaemon("anyFilePath", (e.currentTarget as HTMLInputElement).checked)} />
            <span>
              <b>Show any file on this {computer()}</b>
              <small>Off: only files in the card's folder and its project open. Paired devices are always limited to those.</small>
            </span>
          </label>
        {/if}
      </section>
    {/if}

    <section>
      <div class="label">Terminal</div>
      <div class="grid">
        <span>Font</span>
        <Select label="Terminal font" value={term.fontFamily} options={fontOptions} onchange={(v) => setTerm({ fontFamily: v })} />
        <span>Weight</span>
        <Select
          label="Terminal font weight"
          value={term.bold ? "bold" : "regular"}
          options={[{ value: "regular", label: "Regular" }, { value: "bold", label: "Bold" }]}
          onchange={(v) => setTerm({ bold: v === "bold" })}
        />
        <span>Size</span>
        <div class="stepper">
          <button class="btn small" aria-label="Smaller" onclick={() => setTerm({ fontSize: Math.max(9, term.fontSize - 1) })}>−</button>
          <span class="num">{term.fontSize} pt</span>
          <button class="btn small" aria-label="Larger" onclick={() => setTerm({ fontSize: Math.min(24, term.fontSize + 1) })}>+</button>
        </div>
        <span>Line height</span>
        <div class="stepper">
          <button class="btn small" aria-label="Tighter" onclick={() => setTerm({ lineHeight: Math.max(1, Math.round((term.lineHeight - 0.05) * 100) / 100) })}>−</button>
          <span class="num">{term.lineHeight.toFixed(2)}</span>
          <button class="btn small" aria-label="Looser" onclick={() => setTerm({ lineHeight: Math.min(1.6, Math.round((term.lineHeight + 0.05) * 100) / 100) })}>+</button>
        </div>
      </div>
    </section>

    <section bind:this={aboutEl}>
      <div class="label">About</div>
      <div class="grid about">
        {#if info}
          <span>App</span>
          <span>
            Muster{info.dev ? " Dev" : ""} · commit <code>{info.commit}</code>
            {#if commitWhen(info.commitDate)}<small>{commitWhen(info.commitDate)}</small>{/if}
          </span>
        {/if}
        <span>Daemon</span>
        {#if daemon}
          <span>
            {#if daemon.commit}commit <code>{daemon.commit}</code>{:else}an older build that records no commit{/if}
            {#if commitWhen(daemon.commitDate)}<small>{commitWhen(daemon.commitDate)}</small>{/if}
          </span>
          <span>Data</span>
          <span><code>{daemon.home}</code></span>
        {:else}
          <span class="muted">Not connected.</span>
        {/if}
      </div>
      {#if same === false || (info && daemon && !daemon.commit)}
        <p class="warn">
          The daemon is running a different build from the app, usually because the app was updated while the daemon kept running. Quit Muster, run
          <code>pkill -x musterd</code> in a terminal, and open Muster again. Sessions keep running.
        </p>
      {:else if info?.commit.endsWith("+") || daemon?.commit?.endsWith("+")}
        <small>A <code>+</code> after the commit means the build included changes that were not committed.</small>
      {/if}
      {#if updates.current}
        {@const a = updates.available}
        {#if a}
          <div class="update">
            <span><b>Muster {a.version} is available</b> (you have {updates.current}).</span>
            <small>Update with <code>brew upgrade --cask muster</code>, or download it from the release page.</small>
            <div class="update-actions">
              <button class="btn small" onclick={() => openLink(a.url)}>What's new</button>
              {#if updates.skipped !== a.version}
                <button class="btn small ghost" title="Hide the toolbar note until the next version" onclick={() => updates.skip()}>Skip this version</button>
              {/if}
            </div>
          </div>
        {/if}
        <label class="opt">
          <input type="checkbox" checked={updates.enabled} onchange={(e) => updates.setEnabled((e.currentTarget as HTMLInputElement).checked)} />
          <span>
            <b>Check for new versions</b>
            <small>
              Once a day, asks GitHub for the latest release; nothing else is sent.
              {#if updates.enabled && !a}
                {#if updates.checking}Checking…{:else if updates.latest}Up to date, checked {agoLabel(updates.latest.checkedAt, Date.now())}.{:else if updates.failed}Could not reach GitHub.{/if}
                {#if !updates.checking}<button class="linkish" onclick={(e) => (e.preventDefault(), updates.check(true))}>Check now</button>{/if}
              {/if}
            </small>
          </span>
        </label>
      {/if}
      <div class="grid about">
        <span>Source</span>
        <span><a href={REPO_URL} target="_blank" rel="noreferrer" onclick={(e) => (e.preventDefault(), openLink(REPO_URL))}>github.com/coderhs/muster</a></span>
      </div>
    </section>

    <footer><button class="btn primary" onclick={() => (app.settingsOpen = false)}>Done</button></footer>
  </div>
</Dialog>

<style>
  .body {
    padding: 16px 18px 14px;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
  h2 {
    margin: 0;
    font-size: 15px;
  }
  section {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .opt {
    display: flex;
    gap: 10px;
    align-items: flex-start;
  }
  .opt input {
    margin-top: 3px;
  }
  .opt span {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .opt b {
    font-weight: 500;
  }
  small,
  .muted {
    color: var(--text-2);
    font-size: 12px;
    margin: 0;
  }
  .warn {
    color: var(--s-needs);
    font-size: 12px;
    margin: 0;
  }
  .about span {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 6px;
    min-width: 0;
  }
  code {
    font-family: var(--mono);
    font-size: 12px;
    user-select: text;
    -webkit-user-select: text;
    word-break: break-all;
  }
  .grid {
    display: grid;
    grid-template-columns: 90px 1fr;
    gap: 8px 10px;
    align-items: center;
  }
  .stepper {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .num {
    min-width: 44px;
    text-align: center;
    font-variant-numeric: tabular-nums;
  }
  .update {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 10px 12px;
    border-radius: 8px;
    background: color-mix(in srgb, var(--accent) 8%, transparent);
  }
  .update b {
    font-weight: 600;
  }
  .update-actions {
    display: flex;
    gap: 6px;
    margin-top: 4px;
  }
  .linkish {
    border: 0;
    background: none;
    padding: 0;
    font: inherit;
    color: var(--accent);
    cursor: pointer;
  }
  a {
    color: var(--accent);
  }
  footer {
    display: flex;
    justify-content: flex-end;
  }
</style>
