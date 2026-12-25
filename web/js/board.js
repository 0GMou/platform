// Lays out a screen in columns. Each piece is as high as what it has inside, and goes under others with
// the same space between them, in the order that brings the ends of the columns closest.

// Columns that a piece takes at least, by its class. Those that grow can take more.
const WIDTHS = { wide: 2, whole: 3 };

// Pieces that would end this close, in pixels, end together. So little space is not seen inside them.
const CLOSE = 46;
// Lines that are always seen of a list that shows as many as there is room for.
const LEAST = 3;
// How many ways to place the pieces are followed at the same time.
const WAYS = 200;

const range = (from, to) => Array.from({ length: Math.max(0, to - from) }, (_, index) => from + index);

function lay(board) {
  const pieces = [...board.children];
  const style = getComputedStyle(board);
  const columns = Number(style.getPropertyValue("--columns"));
  board.classList.toggle("laid", columns > 1 && !pieces.some((piece) => piece.classList.contains("long")));
  const lists = pieces.map((piece) => [...piece.querySelectorAll(".some > li")]);
  for (const item of lists.flat()) item.hidden = false;
  for (const piece of [board, ...pieces]) piece.style.cssText = "";
  if (!board.classList.contains("laid")) return;

  const gap = parseFloat(style.rowGap);
  const column = (board.clientWidth + gap) / columns;
  const widthOf = (across) => `${across * column - gap}px`;
  const options = pieces.map(() => []);
  for (const across of range(1, columns + 1)) {
    const fitting = pieces.map((piece, index) => [piece, index]).filter(([piece]) => canTake(piece, across, columns));
    for (const [piece] of fitting) piece.style.width = widthOf(across);
    for (const [piece, index] of fitting) options[index].push(...heights(piece, lists[index]).map((one) => ({ ...one, across })));
  }
  const { places } = best(options, columns, gap);
  places.forEach(({ left, top, across, height, natural, hidden }, index) => {
    const { style } = pieces[index];
    style.width = widthOf(across);
    style.left = `${left * column}px`;
    style.top = `${top}px`;
    if (height > natural) style.minHeight = `${height}px`;
    for (const item of lists[index].slice(lists[index].length - hidden)) item.hidden = true;
  });
  board.style.height = `${Math.max(0, ...places.map(({ top, height }) => top + height))}px`;
}

function canTake({ classList }, across, columns) {
  const [, least = 1] = Object.entries(WIDTHS).find(([name]) => classList.contains(name)) ?? [];
  return across === Math.min(least, columns) || (across > least && classList.contains("grows"));
}

// How high a piece is with each number of lines that it can hide.
function heights(piece, items) {
  const natural = Math.ceil(piece.getBoundingClientRect().height);
  const sizes = items.map((item) => item.getBoundingClientRect().height);
  return range(0, Math.max(0, items.length - LEAST) + 1).map((hidden) => ({
    hidden,
    natural: Math.ceil(natural - sizes.slice(sizes.length - hidden).reduce((sum, size) => sum + size, 0)),
  }));
}

// Places the pieces one after another, and goes on only with the best ways until then.
function best(options, columns, gap) {
  let ways = [{ places: [], ends: range(0, columns).map(() => 0), last: [], cost: 0 }];
  options.forEach((sizes, index) => {
    const lefts = (across) => (index ? range(0, columns - across + 1) : [0]);
    ways = ways
      .flatMap((way) => sizes.flatMap((size) => lefts(size.across).map((left) => put(way, { ...size, left }, sizes[0].across, gap))))
      .sort((one, other) => total(one) - total(other))
      .slice(0, WAYS);
  });
  return ways[0];
}

// What a way costs, in pixels: how high it is and what its columns lack to end together.
function total({ ends, cost }) {
  const end = Math.max(...ends);
  return cost + end + ends.reduce((sum, one) => sum + end - one, 0) / 2;
}

function put(way, size, least, gap) {
  const next = { places: [...way.places], ends: [...way.ends], last: [...way.last] };
  const { left, across, natural, hidden } = size;
  const own = range(left, left + across);
  const top = Math.max(...own.map((column) => next.ends[column]));
  const empty = own.reduce((sum, column) => sum + top - next.ends[column], 0);
  const before = Math.max(0, ...way.places.map((place) => place.top));
  const isBehind = way.places.some((place) => place.top === top && place.left > left);
  const isAlone = !way.places.some((place) => place.top === top);
  // Holes, pieces out of their order, more beginnings than needed, width without need and lines not seen.
  next.cost = way.cost + 2 * empty + 2 * (before - Math.min(before, top)) + (isBehind ? 80 : 0) + (isAlone ? 16 : 0) + 40 * (across - least) + 6 * hidden;
  next.places.push({ ...size, top, height: natural });
  for (const column of own) {
    next.last[column] = next.places.length - 1;
    next.ends[column] = top + natural + gap;
  }
  bringTogether(next);
  return next;
}

// Makes the last pieces of the columns that end almost at the same height end at the same one.
function bringTogether(way) {
  const { places, ends, last } = way;
  for (const end of [...ends].sort((one, other) => other - one)) {
    ends.forEach((own, column) => {
      const lack = end - own;
      const place = places[last[column]];
      if (lack <= 0 || lack > CLOSE || !place || place.height + lack > place.natural + CLOSE) return;
      const all = range(place.left, place.left + place.across);
      if (all.some((other) => last[other] !== last[column])) return;
      places[last[column]] = { ...place, height: place.height + lack };
      for (const other of all) ends[other] = end;
      way.cost += lack / 4;
    });
  }
}

const boards = () => document.querySelectorAll("main .board");
// Fonts, pictures and what is being done change how high a piece is without drawing the screen again.
const observer = new ResizeObserver(() => requestAnimationFrame(() => boards().forEach(lay)));

export function layOut() {
  observer.disconnect();
  boards().forEach((board) => {
    lay(board);
    for (const element of [board, ...board.children]) observer.observe(element);
  });
}

// What gets shorter may still have the height of the others.
document.addEventListener("toggle", (event) => event.target.closest?.(".board") && layOut(), true);
