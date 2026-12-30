<script lang="ts">
  // A quiet "new version" mark above the Settings gear. It opens how to upgrade; it
  // never pops up on its own. Shown while a newer release is out and not skipped.
  import { useApp } from "../state/context";
  import { updates } from "../state/update.svelte";
  import { isMac, isWindows } from "../os";
  import Icon from "./Icon.svelte";
  import Popover from "./Popover.svelte";

  const app = useApp();
  const BREW = "brew upgrade --cask muster";
  let anchor = $state<HTMLButtonElement>();
  let open = $state(false);
  let copied = $state(false);
  const mac = isMac();

  async function copy() {
    try {
      await navigator.clipboard.writeText(BREW);
      copied = true;
      setTimeout(() => (copied = false), 1500);
    } catch {
      app.toast("Could not copy");
    }
  }

  function download(url: string) {
    void app.platform.openUrl(url).catch((e) => app.toast(`Could not open the link: ${e}`));
  }
</script>

{#if updates.nudge}
  {@const n = updates.nudge}
  <button
    class="icon-btn mark"
    bind:this={anchor}
    title="Muster {n.version} is out"
    aria-label="Muster {n.version} is out: how to upgrade"
    aria-expanded={open}
    onclick={() => (open = !open)}><Icon name="update" /><span class="dot"></span></button
  >
  {#if open && anchor}
    <Popover {anchor} onclose={() => (open = false)} width={300}>
      <div class="up">
        <b>Muster {n.version} is out</b>
        <small>You have {updates.current}.</small>
        {#if mac}
          <div class="step">
            <span>With Homebrew, run in a terminal:</span>
            <div class="cmd">
              <code>{BREW}</code>
              <button class="btn small" onclick={copy}>{copied ? "Copied" : "Copy"}</button>
            </div>
            <small>Homebrew quits Muster and stops its daemon. Open Muster again afterwards.</small>
          </div>
          <div class="step">
            <span>Or download it, unzip it and drag Muster.app into Applications, replacing the old one.</span>
            <small>Then quit Muster, run <code>pkill -x musterd</code>, and open Muster again.</small>
          </div>
        {:else if isWindows()}
          <div class="step">
            <span>Download <code>Muster_{n.version}_x64-setup.exe</code> and run it. It installs over this version.</span>
          </div>
        {:else}
          <div class="step">
            <span>Download the <code>.deb</code> for your machine and install it with <code>sudo apt install ./muster_{n.version}_amd64.deb</code> (or <code>_arm64</code>).</span>
            <small>Then quit Muster and open it again.</small>
          </div>
        {/if}
        <small>Running sessions survive the upgrade.</small>
        <div class="actions">
          <button class="btn small primary" onclick={() => download(n.url)}>Download and what's new</button>
          <span class="grow"></span>
          <button
            class="btn small ghost"
            title="Hide this until the next version"
            onclick={() => {
              updates.skip();
              open = false;
            }}>Skip</button
          >
        </div>
      </div>
    </Popover>
  {/if}
{/if}

<style>
  .mark {
    position: relative;
    color: var(--accent);
  }
  .dot {
    position: absolute;
    top: 3px;
    right: 3px;
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--accent);
  }
  .up {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 8px 10px 6px;
    font-size: 12.5px;
  }
  .up b {
    font-size: 13px;
    font-weight: 600;
  }
  .step {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  small {
    color: var(--text-2);
    font-size: 11.5px;
  }
  .cmd {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .cmd code {
    flex: 1;
    padding: 4px 6px;
    border-radius: 5px;
    background: var(--bg-input);
  }
  code {
    font-family: var(--mono);
    font-size: 11.5px;
    user-select: text;
    -webkit-user-select: text;
  }
  .actions {
    display: flex;
    gap: 6px;
    margin-top: 2px;
  }
  .grow {
    flex: 1;
  }
</style>
