// Board reducer. Pure functions over an immutable BoardState.
//
// `cards` always holds the daemon's last word about each card. Optimistic moves live
// in `moves` as overlays (target column + neighbours) and are merged in at view time,
// so a `card.changed` that arrives mid-move (say, a status change) never makes the
// card jump back, and a failed move simply drops its overlay.

import type { Card, Column, Id, Project } from "../protocol/types";
import { colorOr } from "../ui/colors";

export interface PendingMove {
  token: number;
  columnId: Id;
  /** Card the moved card is placed immediately before, i.e. its neighbour below. */
  before?: Id;
  /** Card the moved card is placed immediately after, i.e. its neighbour above. */
  after?: Id;
}

export interface BoardState {
  projectId: Id | null;
  project: Project | null;
  columns: Record<Id, Column>;
  cards: Record<Id, Card>;
  moves: Record<Id, PendingMove>;
  loaded: boolean;
}

export const emptyBoard = (projectId: Id | null = null): BoardState => ({
  projectId,
  project: null,
  columns: {},
  cards: {},
  moves: {},
  loaded: false,
});

export function loadBoard(
  s: BoardState,
  data: { project: Project; columns: Column[]; cards: Card[] },
): BoardState {
  const columns: Record<Id, Column> = {};
  for (const c of data.columns) columns[c.id] = c;
  const cards: Record<Id, Card> = {};
  for (const c of data.cards) cards[c.id] = c;
  // Keep overlays for in-flight moves whose card still exists.
  const moves: Record<Id, PendingMove> = {};
  for (const [id, m] of Object.entries(s.moves)) if (cards[id] && columns[m.columnId]) moves[id] = m;
  return { projectId: data.project.id, project: data.project, columns, cards, moves, loaded: true };
}

export function projectChanged(s: BoardState, p: { project: Project } | { removedId: Id }): BoardState {
  if ("removedId" in p) return p.removedId === s.projectId ? emptyBoard(null) : s;
  if (p.project.id !== s.projectId) return s;
  return { ...s, project: p.project };
}

export function columnChanged(
  s: BoardState,
  p: { column: Column } | { removedId: Id; projectId: Id },
): BoardState {
  if ("removedId" in p) {
    if (p.projectId !== s.projectId || !s.columns[p.removedId]) return s;
    const columns = { ...s.columns };
    delete columns[p.removedId];
    return { ...s, columns };
  }
  if (p.column.projectId !== s.projectId) return s;
  return { ...s, columns: { ...s.columns, [p.column.id]: p.column } };
}

export function cardChanged(s: BoardState, p: { card: Card } | { removedId: Id; projectId: Id }): BoardState {
  if ("removedId" in p) {
    if (p.projectId !== s.projectId || !s.cards[p.removedId]) return s;
    const cards = { ...s.cards };
    delete cards[p.removedId];
    const moves = { ...s.moves };
    delete moves[p.removedId];
    return { ...s, cards, moves };
  }
  const c = p.card;
  if (c.projectId !== s.projectId) {
    // A card that moved to another project leaves this board.
    if (!s.cards[c.id]) return s;
    const cards = { ...s.cards };
    delete cards[c.id];
    return { ...s, cards };
  }
  const prev = s.cards[c.id];
  // Responses and events can race; never let an older copy overwrite a newer one.
  if (prev && prev.updatedAt > c.updatedAt) return s;
  return { ...s, cards: { ...s.cards, [c.id]: c } };
}

let moveToken = 0;

export function beginMove(
  s: BoardState,
  cardId: Id,
  columnId: Id,
  before?: Id,
  after?: Id,
): { state: BoardState; token: number } {
  const token = ++moveToken;
  return {
    state: { ...s, moves: { ...s.moves, [cardId]: { token, columnId, before, after } } },
    token,
  };
}

/** Resolve an optimistic move. On success pass the daemon's card; on failure pass null. */
export function endMove(s: BoardState, cardId: Id, token: number, card: Card | null): BoardState {
  let next = s;
  if (s.moves[cardId]?.token === token) {
    const moves = { ...s.moves };
    delete moves[cardId];
    next = { ...s, moves };
  }
  return card ? cardChanged(next, { card }) : next;
}

export function sortedColumns(s: BoardState): Column[] {
  return Object.values(s.columns).sort((a, b) => a.position - b.position || cmp(a.id, b.id));
}

const cmp = (a: string, b: string) => (a < b ? -1 : a > b ? 1 : 0);

export function compareCards(a: Card, b: Card): number {
  return cmp(a.rank, b.rank) || cmp(a.id, b.id);
}

/** Cards per column in display order, with optimistic moves applied. */
export function cardsByColumn(s: BoardState): Map<Id, Card[]> {
  const out = new Map<Id, Card[]>();
  for (const id of Object.keys(s.columns)) out.set(id, []);
  const moving: Card[] = [];
  for (const c of Object.values(s.cards)) {
    if (s.moves[c.id]) moving.push(c);
    else out.get(c.columnId)?.push(c);
  }
  for (const list of out.values()) list.sort(compareCards);
  // Insert overlaid cards in move order so chained moves resolve predictably.
  moving.sort((a, b) => s.moves[a.id].token - s.moves[b.id].token);
  for (const c of moving) {
    const m = s.moves[c.id];
    const list = out.get(m.columnId);
    if (!list) {
      out.get(c.columnId)?.push(c);
      continue;
    }
    const moved = { ...c, columnId: m.columnId };
    let at = -1;
    if (m.after) {
      const i = list.findIndex((x) => x.id === m.after);
      if (i >= 0) at = i + 1;
    }
    if (at < 0 && m.before) {
      const i = list.findIndex((x) => x.id === m.before);
      if (i >= 0) at = i;
    }
    if (at < 0) at = m.after ? list.length : m.before ? 0 : list.length;
    list.splice(at, 0, moved);
  }
  return out;
}

/**
 * The neighbours `card.move` needs to place a card at `index` of a target list:
 * `before` is the card that will sit directly below it, `after` the one directly above.
 */
export function neighboursAt(list: Card[], index: number, movingId: Id): { before?: Id; after?: Id } {
  const rest = list.filter((c) => c.id !== movingId);
  const i = Math.max(0, Math.min(index, rest.length));
  return { before: rest[i]?.id, after: rest[i - 1]?.id };
}

// ---------- linked card groups ----------

export interface Group {
  /** Id of the group's oldest card. */
  id: Id;
  title: string;
  color: string;
  /** Oldest first. */
  members: Id[];
}

// Hues that do not already mean a status.
const GROUP_COLORS = ["#bf5af2", "#ac8e68", "#ff375f", "#ffd60a", "#5e5ce6"];

/** The group of every card linked, directly or through others, to another card of this board. */
export function groupsOf(links: Iterable<string>, cards: Record<Id, Card>): Map<Id, Group> {
  const near = new Map<Id, Id[]>();
  for (const k of links) {
    const [a, b] = k.split("|");
    if (!cards[a] || !cards[b]) continue;
    for (const [x, y] of [[a, b], [b, a]]) near.set(x, [...(near.get(x) ?? []), y]);
  }
  const out = new Map<Id, Group>();
  const seen = new Set<Id>();
  for (const start of near.keys()) {
    if (seen.has(start)) continue;
    seen.add(start);
    const members = [start];
    for (let i = 0; i < members.length; i++) {
      for (const n of near.get(members[i])!) {
        if (!seen.has(n)) {
          seen.add(n);
          members.push(n);
        }
      }
    }
    const sorted = members.map((id) => cards[id]).sort((a, b) => a.createdAt - b.createdAt || cmp(a.id, b.id));
    const root = sorted[0];
    const hash = [...root.id].reduce((h, c) => (h * 31 + c.charCodeAt(0)) >>> 0, 0);
    const group = {
      id: root.id,
      title: sorted.find((c) => c.groupTitle)?.groupTitle || root.title || "Untitled",
      color: colorOr(sorted.find((c) => c.groupColor)?.groupColor, GROUP_COLORS[hash % GROUP_COLORS.length]),
      members: sorted.map((c) => c.id),
    };
    for (const id of members) out.set(id, group);
  }
  return out;
}

export interface Block {
  /** Stable render key. */
  key: string;
  /** Set when two or more cards of a group share the column. */
  stack?: Group;
  open: boolean;
  cards: Card[];
  /** The cards on screen: all of them, or one for a closed stack. */
  shown: Card[];
}

/** A column's cards with each group gathered at the place of its first card. */
export function blocksOf(
  list: Card[],
  groups: Map<Id, Group>,
  isOpen: (groupId: Id) => boolean,
  selected: Id | null,
  /** Group of a card being dragged: its stack stays one while a member is lifted out. */
  keep?: Id,
): Block[] {
  const byKey = new Map<string, Card[]>();
  for (const c of list) {
    const key = groups.get(c.id)?.id ?? c.id;
    const members = byKey.get(key);
    if (members) members.push(c);
    else byKey.set(key, [c]);
  }
  return [...byKey].map(([key, cards]) => {
    const stack = cards.length > 1 || key === keep ? groups.get(cards[0].id) : undefined;
    const open = !!stack && isOpen(stack.id);
    // A closed stack shows the selected card, else the one that wants attention most.
    const lead = () =>
      cards.find((c) => c.id === selected) ??
      cards.find((c) => c.status === "needs_you") ??
      cards.find((c) => c.failedExit) ??
      cards.find((c) => c.unread) ??
      cards[0];
    return { key, stack, open, cards, shown: !stack || open ? cards : [lead()] };
  });
}

/**
 * The places a card can be dropped before (or after the last of). A card stays with its
 * group, so a column holding group-mates offers only places among them. Otherwise a
 * stack counts as one place, so nothing lands in the middle of it.
 */
export function dropUnits(blocks: Block[], movingGroup: Id | undefined): Card[][] {
  const own = movingGroup ? blocks.find((b) => b.key === movingGroup) : undefined;
  if (own) return own.stack && own.open ? own.cards.map((c) => [c]) : [own.cards];
  return blocks.map((b) => b.cards);
}
