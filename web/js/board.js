// Lays out a screen on equal squares, three in each row. Two rows of them are as high as the window.
// Each piece takes the whole squares that its content needs, so the pieces of a row end together.

// Squares that a piece takes at least in each row, by its class.
const WIDTHS = { wide: 2, whole: 3 };

const spanOf = (piece) => Object.entries(WIDTHS).find(([name]) => piece.classList.contains(name))?.[1] ?? 1;

function lay(board) {
  const pieces = [...board.children];
  const style = getComputedStyle(board);
  const columns = style.gridTemplateColumns.split(" ").length;
  const square = parseFloat(style.gridAutoRows);
  // Neither in a narrow window nor around only one long text.
  if (!square) {
    for (const piece of pieces) piece.style.gridArea = "";
    return;
  }
  const gap = parseFloat(style.rowGap);
  const place = (sizes) => sizes.forEach(({ across, down }, index) => (pieces[index].style.gridArea = `span ${down} / span ${across}`));
  // How many rows each piece takes, in every width that it can have.
  const widths = pieces.map((piece) => {
    const least = Math.min(spanOf(piece), columns);
    return piece.classList.contains("grows") ? Array.from({ length: columns - least + 1 }, (_, more) => least + more) : [least];
  });
  const sizes = pieces.map(() => []);
  board.classList.add("loose");
  for (let more = 0; more < columns; more++) {
    place(widths.map((list) => ({ across: list[more] ?? list[0], down: 1 })));
    pieces.forEach((piece, index) => {
      const across = widths[index][more];
      if (across) sizes[index].push({ across, down: Math.max(1, Math.ceil((piece.offsetHeight + gap - 1) / (square + gap))) });
    });
  }
  board.classList.remove("loose");
  place(best(sizes, columns));
}

// Of every way to choose the width of each piece, the one with fewest rows, fewest empty squares, all
// in their order and the least growing, better in the last pieces.
function best(sizes, columns) {
  const ways = sizes.reduce((found, options) => found.flatMap((way) => options.map((size) => [...way, size])), [[]]);
  const costOf = (way) => {
    const { rows, empty, moved } = pack(way, columns);
    const growth = way.reduce((sum, { across }, index) => sum + (across - sizes[index][0].across) * (sizes.length - index), 0);
    return [rows, empty, moved, growth];
  };
  const isLess = (one, other) => {
    const index = one.findIndex((value, place) => value !== other[place]);
    return index >= 0 && one[index] < other[index];
  };
  return ways.map((way) => [way, costOf(way)]).reduce((one, other) => (isLess(other[1], one[1]) ? other : one))[0];
}

// Puts each piece in the first place with room for it, as the browser does.
function pack(sizes, columns) {
  const taken = [];
  const isFree = (top, left, { across, down }) => {
    for (let row = top; row < top + down; row++) for (let column = left; column < left + across; column++) if (taken[row]?.[column]) return false;
    return true;
  };
  let moved = 0;
  let last = -1;
  for (const size of sizes) {
    let place = 0;
    while ((place % columns) + size.across > columns || !isFree(Math.floor(place / columns), place % columns, size)) place += 1;
    const top = Math.floor(place / columns);
    for (let row = top; row < top + size.down; row++) for (let column = 0; column < size.across; column++) (taken[row] ??= [])[(place % columns) + column] = true;
    if (place < last) moved += 1;
    last = Math.max(last, place);
  }
  const used = sizes.reduce((sum, { across, down }) => sum + across * down, 0);
  return { rows: taken.length, empty: taken.length * columns - used, moved };
}

export function layOut() {
  document.querySelectorAll("main .board").forEach(lay);
}

addEventListener("resize", layOut);
document.fonts.ready.then(layOut);
// What changes the height of a piece without drawing the screen again.
for (const event of ["toggle", "load"]) document.addEventListener(event, (one) => one.target.closest?.(".board") && layOut(), true);
