<script lang="ts">
  import { useApp } from "../state/context";
  import Dialog from "./Dialog.svelte";

  const app = useApp();
  // svelte-ignore state_referenced_locally
  const cardId = app.deletingCard!;
  const card = $derived(app.card(cardId));
  const close = () => (app.deletingCard = null);
</script>

{#if card}
  <Dialog label="Delete card" onclose={close} width={380}>
    <div class="confirm">
      <h3>Delete “{card.title || "Untitled"}”?</h3>
      <p>{card.hasSession ? "Its running session is killed. " : ""}This cannot be undone.</p>
      <div class="cactions">
        <button class="btn" onclick={close} data-autofocus>Cancel</button>
        <button
          class="btn primary"
          style="background:var(--danger)"
          onclick={() => {
            close();
            void app.deleteCard(cardId).catch(() => {});
          }}>Delete</button
        >
      </div>
    </div>
  </Dialog>
{/if}

<style>
  .confirm {
    padding: 18px 20px 16px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  h3 {
    margin: 0;
    font-size: 14px;
  }
  .confirm p {
    margin: 0;
    color: var(--text-2);
  }
  .cactions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 6px;
  }
</style>
