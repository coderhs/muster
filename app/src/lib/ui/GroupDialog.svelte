<script lang="ts">
  import { groupsOf } from "../board/board";
  import { useApp } from "../state/context";
  import Dialog from "./Dialog.svelte";
  import Swatches from "./Swatches.svelte";

  const app = useApp();
  // svelte-ignore state_referenced_locally
  const cardId = app.editingGroup!;
  const group = $derived(groupsOf(app.links, app.board.cards).get(cardId));
  const members = $derived((group?.members ?? []).map((id) => app.board.cards[id]).filter((c) => c != null));
  const running = $derived(members.filter((c) => c.hasSession).length);
  const close = () => (app.editingGroup = null);
  // The group can go while the dialog is open, for example when its cards are deleted elsewhere.
  $effect(() => {
    if (!group) close();
  });

  // What the user has set; empty means automatic.
  const held = (k: "groupTitle" | "groupColor") => members.find((c) => c[k])?.[k] ?? "";
  // svelte-ignore state_referenced_locally
  let title = $state(held("groupTitle"));
  // svelte-ignore state_referenced_locally
  let color = $state(held("groupColor"));
  let deleting = $state(false);

  async function save() {
    // The oldest card holds both; clear other members so an old value cannot win.
    const updates = members.map((c, i) => ({
      id: c.id,
      groupTitle: i === 0 ? title.trim() || null : null,
      groupColor: i === 0 ? color || null : null,
    }));
    const changed = updates.filter((u, i) => u.groupTitle !== (members[i].groupTitle ?? null) || u.groupColor !== (members[i].groupColor ?? null));
    close();
    for (const u of changed) await app.updateCard(u).catch(() => {});
  }

  async function deleteAll() {
    const ids = members.map((c) => c.id);
    close();
    for (const id of ids) await app.deleteCard(id).catch(() => {});
  }
</script>

{#if group}
  <Dialog label="Group of linked cards" onclose={close} width={380}>
    <form
      class="body"
      onsubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      {#if deleting}
        <h3>Delete all {members.length} cards in “{group.title}”?</h3>
        <ul>
          {#each members as c (c.id)}<li>{c.title || "Untitled"} <small>{app.columns.find((x) => x.id === c.columnId)?.title}</small></li>{/each}
        </ul>
        <p>{running ? `${running} running session${running === 1 ? " is" : "s are"} killed. ` : ""}This cannot be undone.</p>
        <div class="actions">
          <button type="button" class="btn" onclick={() => (deleting = false)}>Cancel</button>
          <button type="button" class="btn primary" style="background:var(--danger)" onclick={deleteAll}>Delete {members.length} cards</button>
        </div>
      {:else}
        <h3>Group of {members.length} linked cards</h3>
        <input class="field" aria-label="Group name" placeholder={members[0]?.title || "Untitled"} bind:value={title} data-autofocus />
        <Swatches value={color || group.color} onpick={(c) => (color = c)} />
        <div class="actions">
          <button type="button" class="btn danger" onclick={() => (deleting = true)}>Delete group…</button>
          <span></span>
          <button type="button" class="btn" onclick={close}>Cancel</button>
          <button type="submit" class="btn primary">Save</button>
        </div>
      {/if}
    </form>
  </Dialog>
{/if}

<style>
  .body {
    padding: 18px 20px 16px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  h3 {
    margin: 0;
    font-size: 14px;
  }
  p {
    margin: 0;
    color: var(--text-2);
  }
  ul {
    margin: 0;
    padding-left: 18px;
    max-height: 180px;
    overflow-y: auto;
  }
  small {
    white-space: nowrap;
    color: var(--text-3);
  }
  .actions {
    display: flex;
    gap: 8px;
    justify-content: flex-end;
    margin-top: 6px;
  }
  .actions span {
    flex: 1;
  }
  .danger {
    color: var(--danger);
  }
</style>
