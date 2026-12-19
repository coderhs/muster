<script lang="ts">
  import { focusOnMount } from "./actions";
  import { tick } from "svelte";
  import type { Card, ColumnCategory, Id } from "../protocol/types";
  import { blocksOf, dropUnits, groupsOf, neighboursAt } from "../board/board";
  import { useApp } from "../state/context";
  import CardFace from "./CardFace.svelte";
  import ColumnHeader from "./ColumnHeader.svelte";
  import Icon from "./Icon.svelte";

  const app = useApp();

  // ---------- linked card groups ----------
  const groups = $derived(groupsOf(app.links, app.board.cards));
  let hovered = $state<Id | null>(null);

  const blocks = (columnId: Id, list: Card[], keep?: Id) =>
    blocksOf(list, groups, (g) => app.openStacks.has(`${columnId}:${g}`), app.selectedCardId, keep);
  const units = (columnId: Id, moving: Card) =>
    dropUnits(blocks(columnId, app.byColumn.get(columnId) ?? []), groups.get(moving.id)?.id);
  const shownIn = (columnId: Id) => blocks(columnId, app.byColumn.get(columnId) ?? []).flatMap((b) => b.shown);

  function toggleStack(key: string) {
    const next = new Set(app.openStacks);
    if (!next.delete(key)) next.add(key);
    app.openStacks = next;
  }

  function hover(e: Event) {
    // A touch screen never "leaves", so a tap would keep the board dimmed.
    if (matchMedia("(hover: none)").matches) return;
    const id = (e.target as HTMLElement).closest<HTMLElement>("[data-card-id]")?.dataset.cardId;
    hovered = (id && groups.get(id)?.id) || null;
  }

  /** Move a card before the drop place at `index`, counted without the card itself. */
  function moveTo(card: Card, columnId: Id, index: number) {
    const without = (app.byColumn.get(columnId) ?? []).filter((c) => c.id !== card.id);
    const group = groups.get(card.id)?.id;
    const target = dropUnits(blocks(columnId, without, group), group)[index]?.[0];
    const at = target ? without.findIndex((c) => c.id === target.id) : without.length;
    const { before, after } = neighboursAt(without, at, card.id);
    return app.moveCard(card.id, columnId, before, after);
  }

  // ---------- drag and drop (pointer events: works with mouse, pen and touch) ----------
  interface Drag {
    card: Card;
    pointerId: number;
    startX: number;
    startY: number;
    dx: number;
    dy: number;
    x: number;
    y: number;
    w: number;
    h: number;
    active: boolean;
    overCol: Id | null;
    index: number;
    touchTimer: ReturnType<typeof setTimeout> | null;
  }
  let drag = $state<Drag | null>(null);
  let boardEl: HTMLDivElement;
  let scrollRaf = 0;

  function onCardPointerDown(e: PointerEvent, card: Card) {
    if (e.button !== 0 || drag) return;
    const el = e.currentTarget as HTMLElement;
    const r = el.getBoundingClientRect();
    drag = {
      card,
      pointerId: e.pointerId,
      startX: e.clientX,
      startY: e.clientY,
      dx: e.clientX - r.left,
      dy: e.clientY - r.top,
      x: e.clientX,
      y: e.clientY,
      w: r.width,
      h: r.height,
      active: false,
      overCol: null,
      index: 0,
      touchTimer: null,
    };
    if (e.pointerType === "touch") {
      // On touch, a short hold starts the drag so the board can still scroll.
      drag.touchTimer = setTimeout(() => drag && activate(), 280);
    }
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", cancelDrag);
    window.addEventListener("keydown", onDragKey, true);
  }

  function activate() {
    if (!drag) return;
    drag.active = true;
    app.selectedCardId = drag.card.id;
    hitTest();
    autoScroll();
  }

  function onMove(e: PointerEvent) {
    if (!drag || e.pointerId !== drag.pointerId) return;
    drag.x = e.clientX;
    drag.y = e.clientY;
    if (!drag.active) {
      const moved = Math.hypot(e.clientX - drag.startX, e.clientY - drag.startY);
      if (drag.touchTimer) {
        if (moved > 8) cancelDrag();
        return;
      }
      if (moved < 4) return;
      activate();
    }
    e.preventDefault();
    hitTest();
  }

  function hitTest() {
    if (!drag) return;
    const cols = boardEl.querySelectorAll<HTMLElement>("[data-col-id]");
    let over: HTMLElement | null = null;
    for (const c of cols) {
      const r = c.getBoundingClientRect();
      if (drag.x >= r.left && drag.x <= r.right) over = c;
    }
    if (!over) {
      drag.overCol = null;
      return;
    }
    const colId = over.dataset.colId!;
    const items = [...over.querySelectorAll<HTMLElement>("[data-unit]")];
    let index = items.length;
    for (let i = 0; i < items.length; i++) {
      const r = items[i].getBoundingClientRect();
      if (drag.y < r.top + r.height / 2) {
        index = i;
        break;
      }
    }
    drag.overCol = colId;
    drag.index = index;
  }

  function autoScroll() {
    cancelAnimationFrame(scrollRaf);
    const step = () => {
      if (!drag?.active) return;
      const edge = 48;
      const br = boardEl.getBoundingClientRect();
      if (drag.x < br.left + edge) boardEl.scrollLeft -= 12;
      else if (drag.x > br.right - edge) boardEl.scrollLeft += 12;
      const list = drag.overCol
        ? boardEl.querySelector<HTMLElement>(`[data-col-id="${CSS.escape(drag.overCol)}"] .cards`)
        : null;
      if (list) {
        const lr = list.getBoundingClientRect();
        if (drag.y < lr.top + edge) list.scrollTop -= 10;
        else if (drag.y > lr.bottom - edge) list.scrollTop += 10;
      }
      hitTest();
      scrollRaf = requestAnimationFrame(step);
    };
    scrollRaf = requestAnimationFrame(step);
  }

  function onUp(e: PointerEvent) {
    if (!drag || e.pointerId !== drag.pointerId) return;
    const d = drag;
    endDrag();
    if (!d.active || !d.overCol) return;
    const current = units(d.overCol, d.card).findIndex((u) => u.some((c) => c.id === d.card.id));
    if (d.overCol === d.card.columnId && current === d.index) return;
    void moveTo(d.card, d.overCol, d.index);
  }

  function onDragKey(e: KeyboardEvent) {
    if (e.key === "Escape" && drag) {
      e.preventDefault();
      e.stopPropagation();
      cancelDrag();
    }
  }

  function cancelDrag() {
    endDrag();
  }

  function endDrag() {
    if (drag?.touchTimer) clearTimeout(drag.touchTimer);
    cancelAnimationFrame(scrollRaf);
    drag = null;
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", onUp);
    window.removeEventListener("pointercancel", cancelDrag);
    window.removeEventListener("keydown", onDragKey, true);
  }

  // Suppress the click that follows a drag.
  function onClickCapture(e: MouseEvent) {
    if (justDragged) {
      e.stopPropagation();
      e.preventDefault();
      justDragged = false;
    }
  }
  let justDragged = false;
  $effect(() => {
    if (drag?.active) justDragged = true;
    else if (!drag) setTimeout(() => (justDragged = false), 0);
  });

  // ---------- column reordering by header drag ----------
  interface ColDrag {
    id: Id;
    from: number;
    pointerId: number;
    startX: number;
    x: number;
    active: boolean;
    index: number;
  }
  let colDrag = $state<ColDrag | null>(null);

  function onColPointerDown(e: PointerEvent, id: Id, from: number) {
    if (e.button !== 0 || drag || colDrag) return;
    const t = e.target as HTMLElement;
    if (!t.closest(".head") || t.closest("button, input, select")) return;
    colDrag = { id, from, pointerId: e.pointerId, startX: e.clientX, x: e.clientX, active: false, index: from };
    window.addEventListener("pointermove", onColMove);
    window.addEventListener("pointerup", onColUp);
    window.addEventListener("pointercancel", endColDrag);
  }

  function onColMove(e: PointerEvent) {
    if (!colDrag || e.pointerId !== colDrag.pointerId) return;
    colDrag.x = e.clientX;
    if (!colDrag.active) {
      if (Math.abs(e.clientX - colDrag.startX) < 5) return;
      colDrag.active = true;
    }
    e.preventDefault();
    // Target index among the other columns, by their horizontal midpoints.
    const others = [...boardEl.querySelectorAll<HTMLElement>("[data-col-id]")].filter(
      (el) => el.dataset.colId !== colDrag!.id,
    );
    let index = others.length;
    for (let i = 0; i < others.length; i++) {
      const r = others[i].getBoundingClientRect();
      if (e.clientX < r.left + r.width / 2) {
        index = i;
        break;
      }
    }
    colDrag.index = index;
    const br = boardEl.getBoundingClientRect();
    if (e.clientX < br.left + 40) boardEl.scrollLeft -= 16;
    else if (e.clientX > br.right - 40) boardEl.scrollLeft += 16;
  }

  async function onColUp(e: PointerEvent) {
    if (!colDrag || e.pointerId !== colDrag.pointerId) return;
    const d = colDrag;
    endColDrag();
    if (!d.active) return;
    justDragged = true;
    setTimeout(() => (justDragged = false), 0);
    if (d.index === d.from) return;
    try {
      const { column } = await app.call("column.update", { id: d.id, position: d.index });
      app.applyColumn(column);
    } catch {
      /* toast shown */
    }
  }

  function endColDrag() {
    colDrag = null;
    window.removeEventListener("pointermove", onColMove);
    window.removeEventListener("pointerup", onColUp);
    window.removeEventListener("pointercancel", endColDrag);
  }

  /** Where the drop marker goes: before the column at this index of the full list. */
  const colMarker = $derived.by(() => {
    if (!colDrag?.active) return -1;
    const others = app.columns.filter((c) => c.id !== colDrag!.id);
    const target = others[colDrag.index];
    return target ? app.columns.findIndex((c) => c.id === target.id) : app.columns.length;
  });

  // ---------- column width ----------
  let resizing: { x: number; width: number } | null = null;

  function startResize(e: PointerEvent) {
    if (e.button !== 0) return;
    e.preventDefault();
    const handle = e.currentTarget as HTMLElement;
    handle.setPointerCapture(e.pointerId);
    resizing = { x: e.clientX, width: handle.parentElement!.offsetWidth };
  }

  function resize(e: PointerEvent, id: Id) {
    if (resizing) app.setColumnWidth(id, resizing.width + e.clientX - resizing.x);
  }

  function resizeKey(e: KeyboardEvent, id: Id) {
    const step = e.key === "ArrowLeft" ? -20 : e.key === "ArrowRight" ? 20 : 0;
    if (!step) return;
    // The arrows otherwise move the board's selection.
    e.preventDefault();
    e.stopPropagation();
    app.setColumnWidth(id, (e.currentTarget as HTMLElement).parentElement!.offsetWidth + step);
  }

  // ---------- keyboard ----------
  function locate(id: Id | null): { col: number; row: number } | null {
    if (!id) return null;
    for (let c = 0; c < app.columns.length; c++) {
      const row = shownIn(app.columns[c].id).findIndex((x) => x.id === id);
      if (row >= 0) return { col: c, row };
    }
    return null;
  }

  function cardAt(col: number, row: number): Card | null {
    const list = shownIn(app.columns[col]?.id);
    if (!list.length) return null;
    return list[Math.max(0, Math.min(row, list.length - 1))];
  }

  async function select(id: Id | null) {
    app.selectedCardId = id;
    await tick();
    if (!id) return;
    const el = boardEl?.querySelector<HTMLElement>(`[data-card-id="${CSS.escape(id)}"]`);
    el?.scrollIntoView({ block: "nearest", inline: "nearest" });
    el?.focus({ preventScroll: true });
  }

  function firstCard(): Card | null {
    for (const c of app.columns) {
      const l = app.byColumn.get(c.id);
      if (l?.length) return l[0];
    }
    return null;
  }

  function moveSelection(dc: number, dr: number) {
    const at = locate(app.selectedCardId);
    if (!at) return void select(firstCard()?.id ?? null);
    if (dr) {
      const next = cardAt(at.col, at.row + dr);
      if (next) void select(next.id);
      return;
    }
    // Skip empty columns when moving sideways.
    for (let c = at.col + dc; c >= 0 && c < app.columns.length; c += dc) {
      const next = cardAt(c, at.row);
      if (next) return void select(next.id);
    }
  }

  function moveSelectedCard(dc: number, dr: number) {
    const at = locate(app.selectedCardId);
    if (!at) return;
    const card = cardAt(at.col, at.row)!;
    if (dr) {
      const columnId = app.columns[at.col].id;
      const places = units(columnId, card);
      const target = places.findIndex((u) => u.some((c) => c.id === card.id)) + dr;
      if (target < 0 || target >= places.length) return;
      void moveTo(card, columnId, target).then(() => select(card.id));
    } else {
      const col = app.columns[at.col + dc];
      if (!col) return;
      const list = (app.byColumn.get(col.id) ?? []).filter((c) => c.id !== card.id);
      const { before, after } = neighboursAt(list, Math.min(at.row, list.length), card.id);
      void app.moveCard(card.id, col.id, before, after).then(() => select(card.id));
    }
  }

  function onKey(e: KeyboardEvent) {
    if (e.defaultPrevented || app.openCardId || app.newCard || app.quick || app.projectSettings || app.shortcutsOpen || app.settingsOpen || app.searchOpen || app.fileView || drag) return;
    const t = e.target as HTMLElement;
    if (t.closest("input, textarea, select, [contenteditable], [role=dialog], [role=menu]")) return;
    if (e.metaKey || e.ctrlKey || e.altKey || (e.key === "Enter" && t.closest(".stack-head"))) return;
    const k = e.key;
    const shift = e.shiftKey;
    const map: Record<string, [number, number]> = {
      ArrowLeft: [-1, 0],
      ArrowRight: [1, 0],
      ArrowUp: [0, -1],
      ArrowDown: [0, 1],
      h: [-1, 0],
      l: [1, 0],
      k: [0, -1],
      j: [0, 1],
      H: [-1, 0],
      L: [1, 0],
      K: [0, -1],
      J: [0, 1],
    };
    if (map[k]) {
      e.preventDefault();
      const [dc, dr] = map[k];
      if (shift) moveSelectedCard(dc, dr);
      else moveSelection(dc, dr);
    } else if (k === "Enter" && app.selectedCardId) {
      e.preventDefault();
      app.openCardId = app.selectedCardId;
    } else if (k === "n" || k === "c" || k === "N" || k === "C") {
      e.preventDefault();
      const at = locate(app.selectedCardId);
      const columnId = app.defaultColumn(at ? app.columns[at.col].id : null);
      const anchor = boardEl.querySelector<HTMLElement>(`[data-new-in="${CSS.escape(columnId ?? "")}"]`);
      // N: pick an agent and go; Shift+N: the full dialog.
      if (shift || !anchor) app.newCard = { columnId };
      else app.quick = { anchor, columnId };
    } else if (k === "s" && app.selectedCardId) {
      const c = app.card(app.selectedCardId);
      if (c?.status === "draft") {
        e.preventDefault();
        void app.startCard(c.id).catch(() => {});
      }
    } else if (k === "Escape" && app.selectedCardId) {
      app.selectedCardId = null;
    }
  }

  // ---------- add column ----------
  let adding = $state(false);
  let newTitle = $state("");
  async function addColumn() {
    const title = newTitle.trim();
    adding = false;
    newTitle = "";
    if (!title || !app.currentProjectId) return;
    try {
      const { column } = await app.call("column.create", {
        projectId: app.currentProjectId,
        title,
        category: "started" as ColumnCategory,
      });
      app.applyColumn(column);
    } catch {
      /* toast shown */
    }
  }

  function open(card: Card) {
    app.selectedCardId = card.id;
    app.openCardId = card.id;
  }
</script>

<svelte:window onkeydown={onKey} />

<!-- svelte-ignore a11y_no_static_element_interactions, a11y_click_events_have_key_events, a11y_mouse_events_have_key_events -->
<div class="board" onmouseover={hover} onfocusin={hover} onmouseleave={() => (hovered = null)} bind:this={boardEl} class:dragging={drag?.active || colDrag?.active} onclickcapture={onClickCapture}>
  {#each app.columns as column, ci (column.id)}
    {@const cards = app.byColumn.get(column.id) ?? []}
    {@const visible = drag?.active ? cards.filter((c) => c.id !== drag?.card.id) : cards}
    {@const dropHere = !!drag?.active && drag.overCol === column.id}
    {@const movingGroup = drag?.active ? groups.get(drag.card.id)?.id : undefined}
    {@const shownBlocks = blocks(column.id, visible, movingGroup)}
    {@const places = dropUnits(shownBlocks, movingGroup)}
    {#if colMarker === ci}<div class="col-marker"></div>{/if}
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <section
      class="column"
      data-col-id={column.id}
      style:flex-basis={app.columnWidths[column.id] ? `${app.columnWidths[column.id]}px` : undefined}
      class:over={drag?.active && drag.overCol === column.id}
      class:col-dragging={colDrag?.active && colDrag.id === column.id}
      onpointerdown={(e) => onColPointerDown(e, column.id, ci)}
    >
      <ColumnHeader {column} count={cards.length} index={ci} total={app.columns.length} />
      <div class="cards" role="listbox" aria-label={column.title}>
        {#each shownBlocks as block (block.key)}
          {@const mates = block.key === movingGroup}
          {@const own = mates && !!block.stack && block.open}
          {@const atEnd = dropHere && mates && drag!.index >= places.length}
          {#if dropHere && !own && places[drag!.index]?.[0].id === block.cards[0].id}
            <div class="placeholder" style="height:{drag!.h}px"></div>
          {/if}
          <div
            class="block"
            class:stack={block.stack && !block.open}
            class:group={block.stack && block.open}
            style:--g={groups.get(block.cards[0].id)?.color}
            data-unit={!own && places.some((u) => u[0].id === block.cards[0].id) ? "" : undefined}
          >
            {#if block.stack}
              {@const members = block.stack.members}
              {@const key = `${column.id}:${block.stack.id}`}
              <div class="stack-row">
              <button
                class="stack-head"
                aria-expanded={block.open}
                onclick={() => toggleStack(key)}
                oncontextmenu={(e) => {
                  e.preventDefault();
                  app.editingGroup = members[0];
                }}
              >
                <i></i>
                <span>{block.open ? "▾" : "▸"}</span>
                <span class="name">{block.stack.title}</span>
                <span class="sum">
                  {#each block.cards as c (c.id)}<span class="dot s-{c.status}" title="{c.title}: {c.status.replace('_', ' ')}"></span>{/each}
                  {block.cards.length}
                </span>
              </button>
              <button class="icon-btn" title="Edit group" aria-label="Edit group {block.stack.title}" onclick={() => (app.editingGroup = members[0])}>
                <Icon name="pencil" size={12} />
              </button>
              </div>
            {/if}
            {#each block.shown as card (card.id)}
              {#if dropHere && own && places[drag!.index]?.[0].id === card.id}
                <div class="placeholder" style="height:{drag!.h}px"></div>
              {/if}
              <!-- svelte-ignore a11y_no_static_element_interactions -->
              <div
                class="slot"
                class:linked={groups.has(card.id)}
                class:dim={hovered && !drag?.active && groups.get(card.id)?.id !== hovered}
                data-unit={own ? "" : undefined}
                onpointerdown={(e) => onCardPointerDown(e, card)}
              >
                <CardFace
                  {card}
                  agent={app.agent(card.agentId)}
                  selected={app.selectedCardId === card.id}
                  onselect={() => void select(card.id)}
                  onopen={() => open(card)}
                  onstart={() => void app.startCard(card.id).catch(() => {})}
                />
              </div>
            {/each}
            {#if atEnd && own}
              <div class="placeholder" style="height:{drag!.h}px"></div>
            {/if}
          </div>
          {#if atEnd && !own}
            <div class="placeholder" style="height:{drag!.h}px"></div>
          {/if}
        {/each}
        {#if dropHere && drag && drag.index >= places.length && !shownBlocks.some((b) => b.key === movingGroup)}
          <div class="placeholder" style="height:{drag.h}px"></div>
        {/if}
        {#if !cards.length && !(drag?.active && drag.overCol === column.id)}
          <button class="empty" onclick={(e) => (app.quick = { anchor: e.currentTarget as HTMLElement, columnId: column.id })}>
            <Icon name="plus" size={14} /> New session
          </button>
        {/if}
      </div>
      <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
      <div
        class="resize"
        role="separator"
        aria-orientation="vertical"
        aria-label="Width of {column.title}"
        aria-valuenow={app.columnWidths[column.id] ?? 280}
        aria-valuemin={220}
        aria-valuemax={640}
        tabindex="0"
        title="Drag to resize, double-click to reset"
        onpointerdown={startResize}
        onpointermove={(e) => resize(e, column.id)}
        onpointerup={() => (resizing = null)}
        onpointercancel={() => (resizing = null)}
        ondblclick={() => app.setColumnWidth(column.id, null)}
        onkeydown={(e) => resizeKey(e, column.id)}
      ></div>
    </section>
  {/each}

  {#if colMarker === app.columns.length}<div class="col-marker"></div>{/if}
  <div class="add-col">
    {#if adding}
            <input
        class="field"
        placeholder="Column title"
        bind:value={newTitle}
        use:focusOnMount
        onblur={addColumn}
        onkeydown={(e) => {
          if (e.key === "Enter") addColumn();
          if (e.key === "Escape") {
            e.stopPropagation();
            adding = false;
            newTitle = "";
          }
        }}
      />
    {:else}
      <button class="add-btn" onclick={() => (adding = true)}><Icon name="plus" size={14} />Add column</button>
    {/if}
  </div>
</div>

{#if drag?.active}
  <div class="ghost" style="width:{drag.w}px; transform: translate({drag.x - drag.dx}px, {drag.y - drag.dy}px) rotate(1.5deg)">
    <CardFace card={drag.card} agent={app.agent(drag.card.agentId)} onopen={() => {}} onstart={() => {}} onselect={() => {}} />
  </div>
{/if}

<style>
  .board {
    flex: 1;
    min-height: 0;
    display: flex;
    align-items: stretch;
    gap: 10px;
    padding: 4px 14px 14px;
    overflow-x: auto;
    overflow-y: hidden;
  }
  .board.dragging {
    cursor: grabbing;
  }
  .board.dragging :global(*) {
    cursor: grabbing !important;
  }
  .column {
    position: relative;
    /* Long content must not stretch the column past its width. */
    min-width: 0;
    flex: 0 0 280px;
    display: flex;
    flex-direction: column;
    min-height: 0;
    background: var(--bg-column);
    border-radius: 10px;
    border: 1px solid var(--border);
    transition: background 0.1s;
  }
  .column :global(.head) {
    cursor: grab;
  }
  .column.col-dragging {
    opacity: 0.4;
  }
  .col-marker {
    flex: 0 0 3px;
    margin: 0 -6px;
    border-radius: 2px;
    background: var(--accent);
  }
  .column.over {
    background: color-mix(in srgb, var(--accent) 7%, var(--bg-column));
  }
  .cards {
    flex: 1;
    min-height: 40px;
    overflow-y: auto;
    padding: 2px 8px 10px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .resize {
    position: absolute;
    top: 0;
    bottom: 0;
    right: -7px;
    width: 9px;
    z-index: 2;
    cursor: col-resize;
    touch-action: none;
  }
  .resize:hover,
  .resize:focus-visible {
    background: color-mix(in srgb, var(--accent) 45%, transparent);
    border-radius: 3px;
    outline: none;
  }
  .stack-row {
    display: flex;
    align-items: center;
    gap: 2px;
  }
  .stack-row .stack-head {
    flex: 1;
    min-width: 0;
  }
  .block {
    flex: none;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .group {
    padding: 3px;
    border: 1px solid color-mix(in srgb, var(--g) 70%, transparent);
    border-radius: 10px;
    background: color-mix(in srgb, var(--g) 6%, transparent);
  }
  /* The edges of the cards underneath a closed stack. */
  .stack {
    margin-bottom: 8px;
  }
  .stack .slot :global(.card:not(.selected)) {
    box-shadow:
      0 4px 0 -1px var(--bg-card),
      0 5px 0 -1px var(--g),
      0 9px 0 -3px var(--bg-card),
      0 10px 0 -3px var(--g);
  }
  .stack-head {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 2px 4px;
    border: 0;
    border-radius: 4px;
    background: transparent;
    color: var(--text);
    font-size: 11.5px;
    font-weight: 600;
    text-align: left;
  }
  .stack-head i {
    flex: none;
    width: 8px;
    height: 8px;
    border-radius: 2px;
    background: var(--g);
  }
  .stack-head .name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .sum {
    margin-left: auto;
    display: flex;
    align-items: center;
    gap: 3px;
    font-weight: 400;
    color: var(--text-2);
  }
  .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--s-idle);
  }
  .dot.s-running {
    background: var(--s-running);
  }
  .dot.s-needs_you {
    background: var(--s-needs);
  }
  .dot.s-done {
    background: var(--s-done);
  }
  .dot.s-exited {
    background: var(--s-exited);
  }
  .slot {
    position: relative;
    transition: opacity 0.12s;
  }
  .slot.dim {
    opacity: 0.35;
  }
  .slot.linked::after {
    content: "";
    position: absolute;
    left: 1px;
    top: 7px;
    bottom: 7px;
    width: 3px;
    border-radius: 2px;
    background: var(--g);
    pointer-events: none;
  }
  .placeholder {
    flex: none;
    border-radius: var(--radius);
    background: color-mix(in srgb, var(--accent) 12%, transparent);
    border: 1.5px dashed color-mix(in srgb, var(--accent) 60%, transparent);
  }
  .empty {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    height: 36px;
    border: 1px dashed var(--border-strong);
    border-radius: var(--radius);
    background: transparent;
    color: var(--text-3);
  }
  .empty:hover {
    color: var(--text-2);
    background: var(--bg-hover);
  }
  .add-col {
    flex: 0 0 240px;
    padding-top: 2px;
  }
  .add-btn {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    height: 34px;
    padding: 0 10px;
    border-radius: 10px;
    border: 1px dashed var(--border-strong);
    background: transparent;
    color: var(--text-2);
  }
  .add-btn:hover {
    background: var(--bg-hover);
    color: var(--text);
  }
  .ghost {
    position: fixed;
    left: 0;
    top: 0;
    z-index: 200;
    pointer-events: none;
    filter: drop-shadow(0 12px 24px rgba(0, 0, 0, 0.35));
    opacity: 0.95;
  }
</style>
