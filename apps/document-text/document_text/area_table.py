"""토지이용계획 용지별 면적, read from a table's own cells and shown only when it proves itself.

A page's text prints a table line by line, which splits a merged label over its rows, glues
numbers of narrow columns together and puts a 비고 number beside the area. The ruled cells keep
all three apart, and say which rows stand under which group: a label's column is its depth, and a
merged cell covers the rows under it.

A table is read only if one area column adds up exactly as the cells nest: the rows of every group
to that group's 소계, and the top rows to the table's 합계. Whether that 합계 is the complex's own
area is the reader's second check, made where the official area is known.

A 관리기본계획 prints the 용도별 구역 of the complex (산업시설구역, 지원시설구역) in such a table too. It
is asked for apart (`ZONES`), for it is another plan's: never beside a 용지 of the 토지이용계획.
"""

from __future__ import annotations

import re
from dataclasses import dataclass, field

Grid = list[list[str | None]]

TOTAL = {"계", "합계", "총계", "총면적", "산업단지계", "총합계", "전체"}
SUBTOTAL = {"소계", "중계", "계", "합계"}
NUMBER = re.compile(r"^(\d[\d,]*(?:\.\d+)?)%?$")
REPLACED = re.compile(r"기정|당초|변경전|최종승인시")
PRIOR = re.compile(REPLACED.pattern + r"|증·?감")
BOTH = re.compile(r"변경(?!이?전)|전[·,및/]*후")
NOT_LAND_USE = re.compile(r"업종|현황(?:[(\s]|$)|코드|CODE|건폐율|용적률|지목|필지수|공급(?:계획|대상|방법|가격)|처분|분양계획")
OTHER_ROW = re.compile(r"^(?:전|답|임야|[유무]상공급.*)$")  # a table of 지목, or of lots to sell
NAME = re.compile(r"^(?=.*[가-힣A-Z])(?!.*및$)(?!.*(?:소계|\ufffd|용지[가-힣]|\(\d\d\)[가-힣])).{1,30}$")  # longer is a cell whose group could not be told from it; letters after a 업종's code (26): it was read into the middle of a name of two lines
OUTSIDE = re.compile(r"^(?:지구|구역|단지)[외밖]")
UNFINISHED = re.compile(r"(?:및|,|·)$")
NOT_COUNTED = re.compile(r"제외|중복")
MARKED = re.compile(r"(?<=\.\d)\d\)$")  # 1,234.51): the figure 1,234.5 and its note 1)
FOOTNOTE = re.compile(r"(?:주\d*\)|\(?주\d+\)?|(?<![(\d])\d\)|\*+|∎|소계|합계)$")
BULLET = re.compile(r"^(?:[-:•▹▪■□￭∙]|[①-⑳]|[Ⅰ-Ⅹ]\.)+")
DOTS = dict.fromkeys(map(ord, "\u00b7\u0387\u119e\u2024\u2027\u2219\u22c5\u30fb\u318d\uff65"), "\u00b7")  # the middle dots documents use for one another
LAND_USE = re.compile(r"용지")
ZONES = re.compile(r"^(?:산업|지원|공공)(?:시설|용지|시설용지)?구역|^(?:산업|지원|공공)시설용지")
ZONES_TITLE = re.compile(r"관리할.{0,14}면적|용도별구[역획]")
UNREADABLE = "\ufffd"  # stands for a cell whose letters are printed over each other


@dataclass(eq=False)
class Node:
    depth: int
    lines: list[str]  # the cell's lines without white space; a cell around its group holds the group's too
    value: float | None = None
    ratio: float | None = None
    kids: list[Node] = field(default_factory=list)

    @property
    def raw(self) -> str:
        return "".join(self.lines)

    @property
    def whole(self) -> str:
        """Its words and its group's, in the order they stand in."""
        return "".join(map(unsummed, self.lines)) + "".join(kid.whole for kid in self.kids)

    @property
    def name(self) -> str:
        return plain(self.own_words())

    def own_words(self) -> str:
        """The cell's words less its group's: they follow its own in some order, end its lines, or stand between them."""
        if not self.kids:
            return "".join(line for line in self.lines if line != "소계")
        inner = [word for kid in self.kids for line in kid.lines if (word := unsummed(line))]
        lines = [unsummed(line) for line in self.lines]
        raw = "".join(lines)
        for rows in ("".join(inner), "".join(kid.whole for kid in self.kids)):
            own = len(raw) - len(rows)
            if rows and own > 0 and sorted(raw[own:]) == sorted(rows):
                return raw[:own]
        if lines and (lines[0].endswith("용지") or (lines[0] not in inner and lines[1:] == inner[: len(lines) - 1])):
            return lines[0]
        left, missing = list(lines), 0
        for word in inner:
            at = next((i for i, line in enumerate(left) if line.endswith(word)), None)
            if at is None:
                missing += 1
            else:
                left[at] = left[at].removesuffix(word)
        # Two rows may give the group its very name (공원 and 녹지 of 공원녹지); three or a printed 소계 do not.
        between = lines != self.lines or (len(self.kids) > 2 and len(lines) > 1 and not missing)
        return "".join(left) if between and any(left) else raw


@dataclass(frozen=True)
class Row:
    label: str
    parent: str | None
    depth: int
    area_m2: float
    ratio_pct: float | None


@dataclass(frozen=True)
class AreaTable:
    total: float
    rows: tuple[Row, ...]  # as the table lists them, each group before its rows
    replaced: tuple[float, ...] = ()  # the 합계 of the plan it changes, printed in the same row
    header: tuple[str, ...] = ()  # the cells over the 합계


def compact(cell: str | None) -> str:
    return re.sub(r"[\s\0]", "", cell or "").translate(DOTS)  # some PDFs pad their letters with NUL


def words(cell: str | None) -> list[str]:
    return [compact(line) for line in (cell or "").split("\n") if line.strip()]


def unsummed(line: str) -> str:
    return re.sub(r"[소중]계$", "", line)


def plain(label: str) -> str:
    """A label without its bullet and its note's mark."""
    return FOOTNOTE.sub("", BULLET.sub("", label)).rstrip(",")


def number(cell: str | None) -> float | None:
    """The cell's number: its first line, so a bracketed second figure (중복 결정) is not the area."""
    first = re.sub(r"(?<=[\d,.])\s+(?=[\d,.])", "", (cell or "").replace("\0", " ").strip().split("\n")[0].strip())
    match = NUMBER.match(MARKED.sub("", first))
    return float(match.group(1).replace(",", "")) if match else None


def number_or_nothing(cell: str | None) -> float:
    return number(cell) or 0.0


def places(cell: str | None) -> int:
    first = MARKED.sub("", (cell or "").strip().split("\n")[0])
    return len(first.split(".")[1].rstrip("% ")) if "." in first else 0


def total_row(grid: Grid, start: int = 0) -> int | None:
    """The first row that is all of it: named so, or whose 구성비 is 100 (one table's is called 소계)."""
    for index, row in enumerate(grid[start:], start=start):
        label = first_label(row)
        figures = [number(c) for c in row]
        if any((f or 0) > 100 for f in figures) and (label in TOTAL or (100.0 in figures and number(label) is None)):
            return index
    return None


def headers(grid: Grid, until: int, column: int) -> str:
    own = [compact(row[column]) for row in grid[:until] if row[column] is not None]
    return " ".join(own)


def first_label(row: list[str | None]) -> str:
    return next((compact(cell) for cell in row if compact(cell)), "")


def own_label(row: list[str | None]) -> str:
    """The label nearest the row's figures; the ones before it are its groups'."""
    until = next((k for k, cell in enumerate(row) if number(cell) is not None), len(row))
    return next((plain(label) for cell in reversed(row[:until]) if (label := compact(cell)) and label not in SUBTOTAL), "")


def not_land_use(grid: Grid, at: int) -> bool:
    return bool(NOT_LAND_USE.search(" ".join(compact(c) for row in grid[:at] for c in row if c))) or any(
        OTHER_ROW.match(first_label(row)) for row in grid[at + 1 :]
    )


def one_row_each(rows: Grid, labels: int, column: int) -> Grid:
    """The rows with a cell of several rows taken apart: as many labels as figures, line by line."""
    out: Grid = []
    for row in rows:
        lines = [[line for line in (cell or "").split("\n") if line.strip()] for cell in row]
        count = len(lines[column])
        label = max((k for k in range(labels) if lines[k]), default=None)
        if count < 2 or label is None or len(lines[label]) != count:
            out.append(row)
            continue
        for i in range(count):
            out.append([
                lines[k][i] if k >= label and len(lines[k]) == count else row[k] if i == 0 else None
                for k in range(len(row))
            ])
    return out


def nest(rows: Grid, labels: int, column: int, ratio: int | None, blank_parts: bool) -> list[Node] | None:
    """The rows as a tree by the column their label stands in; None when a number has no label.

    An empty cell before a label is drawn both under the group the row is in and beside it when the
    group is over: `blank_parts` reads it the second way, and the sums say which way holds."""
    top: list[Node] = []
    stack: list[Node] = []
    for row in rows:
        named = [(k, compact(row[k])) for k in range(labels) if compact(row[k])]
        if named and named[0][1] in ("구분", "구분."):
            continue  # the header again, on the table's next page
        if stack and named and UNFINISHED.search(stack[-1].raw) and not any(compact(cell) for cell in row[labels:]):
            stack[-1].lines.append(named[-1][1])  # the page's end cut the label in two
            continue
        value, share = number(row[column]), number(row[ratio]) if ratio is not None else None
        if ratio is not None and share is None and any(NOT_COUNTED.search(compact(cell)) for cell in row[column + 1 :]):
            value = None  # it stands on ground another row already counts
        if not named:
            if value:
                return None
            continue
        if blank_parts:
            over = next((k for k in range(named[0][0]) if row[k] is not None), None)
            while over is not None and stack and stack[-1].depth >= over:
                stack.pop()
        for at, (k, text) in enumerate(named):
            if stack and not stack[0].lines and stack[0].kids and k < stack[0].kids[0].depth and at + 1 < len(named) and named[at + 1][1] not in SUBTOTAL:
                stack = stack[:1]  # the page's end cut the group in two: its 소계 is before it, its name after
                stack[0].depth, stack[0].lines = k, words(row[k])
                continue
            while stack and stack[-1].depth >= k:
                stack.pop()
            if text in SUBTOTAL:
                if not stack or stack[-1].value is not None:  # its group's name was not printed
                    stack.clear()
                    top.append(Node(k - 1, []))
                    stack.append(top[-1])
                break
            node = Node(k, words(row[k]))
            (stack[-1].kids if stack else top).append(node)
            stack.append(node)
        stack[-1].value, stack[-1].ratio = value or 0.0, share
    return top


def closes(node: Node, unit: float) -> bool:
    """Whether every group under `node` adds up; a group with no 소계 is worth its rows' sum."""
    if not all(closes(kid, unit) for kid in node.kids):
        return False
    if not node.kids:
        return node.value is not None
    inside = sum(kid.value or 0.0 for kid in node.kids)
    if node.value is None:
        node.value = round(inside, 4)
    return abs(node.value - inside) <= unit * (len(node.kids) + 1) / 2 + 1e-6


def under_their_sums(nodes: list[Node], unit: float) -> list[Node]:
    """A list printed without steps, put under its groups: a row followed by rows that add up to it."""
    out: list[Node] = []
    left = list(nodes)
    while left:
        node = left.pop(0)
        if not node.kids and node.value:
            inside = 0.0
            for count, kid in enumerate(left, start=1):
                inside += kid.value or 0.0
                if count > 1 and abs(inside - node.value) <= unit * (count + 1) / 2 + 1e-6:
                    node.kids, left = under_their_sums(left[:count], unit), left[count:]
                    break
                if inside > node.value + unit * (count + 1):
                    break
        out.append(node)
    return out


def shares_hold(nodes: list[Node], total: float) -> bool:
    return all(
        (node.ratio is None or abs((node.value or 0.0) / total * 100 - node.ratio) <= 0.11) and shares_hold(node.kids, total)
        for node in nodes
    )


def groups_hold(nodes: list[Node], total: float) -> bool:
    """Whether the groups the sums made have the shares printed for them; a share of a row with no
    figure means one that could not be read."""
    return all(
        (node.ratio is None or (node.value and not node.kids) or abs((node.value or 0.0) / total * 100 - node.ratio) <= 0.2)
        and groups_hold(node.kids, total)
        for node in nodes
    )


def listed(nodes: list[Node], parent: str | None, depth: int, shares: bool) -> list[Row]:
    out = []
    for node in nodes:
        if node.value and node.kids and not node.name:  # a group of no name: its rows are the table's own
            out.extend(listed(node.kids, parent, depth, shares))
        elif node.value:  # a '-' row, or the notes under a table, has nothing to show
            out.append(Row(node.name, parent, depth, node.value, node.ratio if shares else None))
            out.extend(listed(node.kids, node.name, depth + 1, shares))
    return out


def one_list(nodes: list[Node]) -> list[Node]:
    """Every row beside the others, for a table whose steps are not where its sums are."""
    return [row for node in nodes for row in (Node(0, node.lines, node.value, node.ratio), *one_list(node.kids))]


def upright(grid: Grid) -> Grid:
    """A table of zones as the others are printed: one row for each zone, the 합계 first."""
    if any(first_label(row) in TOTAL for row in zip(*grid, strict=True)):  # its zones stand side by side
        grid = [[re.sub(r"\s*\(㎡\)$", "", cell) if cell else cell for cell in row] for row in zip(*grid, strict=True)]
    at = total_row(grid)
    if at is not None and at == len(grid) - 1:
        first = next(i for i, row in enumerate(grid) if any(number(cell) is not None for cell in row))
        grid = [*grid[:first], grid[at], *grid[first:at]]
    return grid


def read(grid: Grid, rows: re.Pattern[str] = LAND_USE) -> AreaTable | None:
    """The table's rows if its area column adds up, else None. A grid that goes on into a second
    table (용도지역, then 토지이용계획) has a 합계 for each."""
    at = total_row(grid)
    while at is not None:
        table = read_from(grid, at, rows)
        if table is not None:
            return table
        at = total_row(grid, at + 1)
        while at is not None and max(map(number_or_nothing, grid[at])) < max(map(number_or_nothing, grid[total_row(grid) or 0])):
            at = total_row(grid, at + 1)  # a group's 계
    return None


def read_from(grid: Grid, at: int, wanted: re.Pattern[str]) -> AreaTable | None:
    total = grid[at]
    width = len(total)
    figures = [k for k in range(width) if number(total[k]) is not None]
    labels = figures[0]
    if labels == 0 or not_land_use(grid, at):
        return None
    ratios = [k for k in figures if number(total[k]) == 100.0]
    areas = [
        k for k in figures if k not in ratios and (number(total[k]) or 0.0) > 100 and not PRIOR.search(headers(grid, at, k))
    ]
    if not areas:
        return None
    # The whole is the largest of a table split by 공구, and of two plans of one size the later one,
    # printed to the right. Only that column is read: when it does not add up, the plan beside it
    # would, and would be the old one.
    column = max(areas, key=lambda k: (number(total[k]) or 0.0, k))
    target = number(total[column]) or 0.0
    body = one_row_each(grid[at + 1 :], labels, column)

    def disagreement(share: int) -> tuple[bool, float]:
        pairs = [(number(row[column]), number(row[share])) for row in body]
        off = sum(abs(area / target * 100 - (printed or 0.0)) for area, printed in pairs if area is not None)
        return PRIOR.search(headers(grid, at, share)) is not None, off  # the old plan's shares can lie nearer by rounding

    ratio = min((k for k in ratios if k > column), key=disagreement, default=None)
    replaced = tuple(number_or_nothing(total[k]) for k in figures if k not in ratios and REPLACED.search(headers(grid, at, k)))
    unit = 10.0 ** -max(places(row[column]) for row in [total, *body])
    for blank_parts in (False, True):
        for steps in ("ruled", "summed", "none"):
            top = nest(body, labels, column, ratio, blank_parts) or []
            if ratio is not None and all(node.ratio is not None or not node.value for node in top[:2]):
                # A row with an area and no share of the whole is outside it: the 진입도로 under a table.
                top = [node for node in top if node.ratio is not None or node.kids or not node.value]
            # A named row that is 100 % and not the 합계 is another whole, the 진입도로 outside the complex; one of
            # no name is the 합계 of a second table, which may be the plan that replaces this one.
            top = [node for node in top if not OUTSIDE.search(node.name) and not (node.name and node.ratio == 100.0 and node.value != target)]
            while len(around := [node for node in top if node.value or node.kids]) == 1 and around[0].kids and around[0].value in (None, target):
                top = around[0].kids  # one cell around every row (산업단지) is the table's side title
            if steps == "none":
                top = one_list(top)
            if steps != "ruled":
                top = under_their_sums(top, unit)
            if not top or not closes(Node(-1, [], target, kids=top), unit):
                continue
            if steps != "ruled" and not groups_hold(top, target):
                continue
            # The areas are proven by their sums; a printed share that disagrees with them is left out.
            rows = listed(top, None, 0, shares_hold(top, target))
            if any(wanted.search(row.label) for row in rows) and all(NAME.match(row.label) for row in rows):
                header = tuple(dict.fromkeys(compact(cell) for row in grid[:at] for cell in row if cell))
                return AreaTable(target, tuple(rows), replaced, header)
    return None


def whole_complex(found: list[tuple[int, AreaTable]], official_m2: float) -> tuple[int, AreaTable] | None:
    """The document's table of the whole complex, with its page: its 합계 is the official area (kept
    in whole m2). A 단계 or 공구 table, and a 시설 조서 that adds up by itself, are not it.
    Of several the most detailed, then the last: 변경 is printed after 기정, 도면 repeat the table."""
    held = [entry for entry in found if abs(entry[1].total - official_m2) <= 1.0]
    return max(held, key=lambda entry: (len(entry[1].rows), entry[0]), default=None)


def says_the_whole(pages: list[tuple[int, list[Grid]]], official_m2: float, rows: re.Pattern[str] = LAND_USE) -> bool:
    """Whether some table of 용지 has the official area for its 합계, read or not: an older notice's
    table of the same size is then the plan this one replaced."""
    for _, grids in pages:
        for grid in grids:
            at = total_row(grid)
            if at is None or not_land_use(grid, at) or not any(abs((number(cell) or 0.0) - official_m2) <= 1.0 for cell in grid[at]):
                continue
            if sum(bool(rows.search(first_label(row))) for row in grid[at + 1 :]) >= 2:
                return True
    return False


def contradicts(grid: Grid, table: AreaTable, rows: re.Pattern[str] = LAND_USE) -> bool:
    """Whether the grid, read or not, is a plan of the table's total with another figure for one of
    its rows: of two such plans in one document the later replaces the earlier."""
    at = total_row(grid)
    if at is None or not_land_use(grid, at):
        return False
    columns = [k for k in range(len(grid[at])) if not PRIOR.search(headers(grid, at, k))]
    if not any(abs(number_or_nothing(grid[at][k]) - table.total) <= 1.0 for k in columns):
        return False
    names = [own_label(row) for row in grid[at + 1 :]]
    if sum(bool(rows.search(name)) and names.count(name) == 1 for name in names) < 2:
        return False
    labels = [row.label for row in table.rows]
    areas = {row.label: row.area_m2 for row in table.rows if labels.count(row.label) == 1}
    for name, row in zip(names, grid[at + 1 :], strict=True):
        figures = [figure for k in columns if (figure := number(row[k])) is not None]
        if name in areas and names.count(name) == 1 and figures and all(abs(figure - areas[name]) > 1.0 for figure in figures):
            return True
    return False


def standing_tables(
    readings: list[list[tuple[int, list[Grid]]]], rows: re.Pattern[str] = LAND_USE
) -> tuple[list[tuple[int, AreaTable]], list[AreaTable]]:
    """The document's proven tables by every reading, and those a later table of it contradicts."""
    stand, fallen = [], []
    for reading in readings:
        for page, index, table in tables(reading, rows):
            later = [grid for at, grids in reading if at == page for grid in grids[index + 1 :]]
            later += [grid for other in readings for at, grids in other if at > page for grid in grids]
            if any(contradicts(grid, table, rows) for grid in later):
                fallen.append(table)
            else:
                stand.append((page, table))
    return stand, fallen


def tables(pages: list[tuple[int, list[Grid]]], rows: re.Pattern[str] = LAND_USE) -> list[tuple[int, int, AreaTable]]:
    """Each proven table with the page it starts on and its place there; one cut by the page's end goes on in the
    first table of the next page that is as wide and has no 합계 of its own."""
    out = []
    for index, (page, grids) in enumerate(pages):
        for place, grid in enumerate(grids):
            table = read(grid, rows)
            if table is None and grid is grids[-1] and total_row(grid) is not None and index + 1 < len(pages):
                after, following = pages[index + 1]
                if after == page + 1 and following and len(following[0][0]) == len(grid[0]) and total_row(following[0]) is None:
                    table = read(grid + following[0], rows)
            if table is not None:
                out.append((page, place, table))
    return out


def letters(page) -> list[dict]:
    return [char for char in page.chars if "가" <= char["text"] <= "힣"]


def overprinted(page) -> list[tuple[float, float]]:
    """Where a letter stands on another: two lines printed over each other come out as one mixed word."""
    found = []
    line: list[dict] = []
    for char in sorted(letters(page), key=lambda char: char["x0"]):
        line = [other for other in line if other["x1"] - char["x0"] > char["width"] / 2]
        found += [(char["x0"], char["top"]) for other in line if abs(other["top"] - char["top"]) < char["height"] / 2]
        line.append(char)
    return found


def cut_short(page, table) -> bool:
    """Whether the table's left side is not where its labels begin: a word stands across it."""
    left, top, _, bottom = table.bbox
    return any(
        char["x0"] < left - 1 and char["x1"] > left - char["width"] / 2 and top < (char["top"] + char["bottom"]) / 2 < bottom
        for char in letters(page)
    )


def printed(page, x0: float, top: float, x1: float, bottom: float) -> str | None:
    """The words whose letters have their middle in the box: a crop would give a letter on its edge to both sides."""

    def inside(thing: dict) -> bool:
        across, down = (thing["x0"] + thing["x1"]) / 2, (thing["top"] + thing["bottom"]) / 2
        return thing["object_type"] == "char" and x0 <= across < x1 and top <= down < bottom

    return page.filter(inside).extract_text() or None


def named(page, table, mixed: list[tuple[float, float]]) -> Grid:
    """The table's cells. A group may have no ruled label cell (its side is left open, or drawn around
    the rows under it alone): what the page prints left of its own row and of the rows under it is its
    label, for a long name stands beside them all."""
    grid = table.extract()
    open_sided: list[tuple[list[str | None], list[float]]] = []  # a group's own cells, and the box beside its rows
    under = False
    for row, cells in zip(table.rows, grid, strict=True):
        first = next((i for i, cell in enumerate(row.cells) if cell), 0)
        _, top, _, bottom = row.bbox

        def ruled(x: float, middle: float = (top + bottom) / 2) -> bool:
            # A cell from the table's top on is drawn around its whole side, not around a group.
            return any(cell[0] < x and table.bbox[1] + 1 < cell[1] < middle < cell[3] for cell in table.cells)

        under = under and first > 0 and not ruled(open_sided[-1][1][2])
        if first and (compact(cells[first]) in SUBTOTAL or not re.search(r"[가-힣A-Za-z]", cells[first] or "")) and not ruled(row.cells[first][0]):
            open_sided.append((cells, [table.bbox[0], top, row.cells[first][0], bottom]))
            under = True
        elif under:
            open_sided[-1][1][3] = bottom
    for cells, box in open_sided:
        cells[0] = printed(page, *box)
    for x, y in mixed:
        for row, cells in zip(table.rows, grid, strict=True):
            for i, cell in enumerate(row.cells):
                if cell and cell[0] <= x < cell[2] and cell[1] <= y < cell[3]:
                    cells[i] = UNREADABLE
    return grid


def in_reading_order(found: list) -> list:
    """The tables column by column: a page may show two pages of the notice side by side."""
    columns: list[list] = []
    for table in sorted(found, key=lambda table: table.bbox[0]):
        if columns and table.bbox[0] < max(other.bbox[2] for other in columns[-1]) - 1:
            columns[-1].append(table)
        else:
            columns.append([table])
    return [table for column in columns for table in sorted(column, key=lambda table: table.bbox[1])]


def caption(page, table, others: list) -> list[str]:
    """The two lines over the table in its own column of the page; its unit's line is not one."""
    x0, top, x1, _ = table.bbox
    left = max([other.bbox[2] for other in others if other.bbox[2] <= x0], default=page.bbox[0])
    right = min([other.bbox[0] for other in others if other.bbox[0] >= x1], default=page.bbox[2])
    over = [other.bbox[3] for other in others if other.bbox[3] <= top + 1 and other.bbox[0] < x1 and other.bbox[2] > x0]
    above = max(over, default=page.bbox[1])
    if top - above < 1:
        return []
    lines = (page.crop((left, above, right, top), strict=False).extract_text() or "").split("\n")
    return [line for line in map(compact, lines) if line and not line.startswith(("(단위", "단위"))][-2:]


def captioned(grid: Grid, lines: list[str], rows: re.Pattern[str] = LAND_USE) -> Grid:
    """The grid under its caption as a header of every column, when the line over it says it is the
    plan being replaced, or the heading and that line that it is not of the plan at all."""
    lines = [line for line in lines if len(line) <= 40]  # a longer one is a sentence
    prior = lines and REPLACED.search(lines[-1]) and not BOTH.search(lines[-1])
    other = any(map(NOT_LAND_USE.search, lines)) and not any("토지이용계획" in line for line in lines)
    if rows is ZONES and lines and ZONES_TITLE.search(lines[-1]):
        other = False  # the line over the title is the end of the section before it
    return [[" ".join(lines)] * len(grid[0]), *grid] if prior or other else grid


def closed_sides(page) -> dict:
    """find_tables settings that close the tables' outer sides at the ends of the horizontal rules."""
    level = [e for e in page.edges if e["orientation"] == "h" and e["width"] > page.width / 4]
    return {"explicit_vertical_lines": [min(e["x0"] for e in level), max(e["x1"] for e in level)]} if level else {}


def page_grids(page, rows: re.Pattern[str] = LAND_USE) -> tuple[list[Grid], ...]:
    """A pdfplumber page's ruled tables: as ruled, and with their outer sides closed.

    Notices often leave a table's sides open, which drops its first and last columns, or only the
    cells that name a group. The sides are closed where the page's rules end and, for tables of
    other widths, where each table's own do. The same lines cut the cells of a narrower table, so
    every reading is kept and the one that adds up with the most rows is the table."""
    page = page.dedupe_chars()  # a bold word is often printed twice over itself
    mixed = overprinted(page)
    ruled = page.find_tables()
    alone = []
    for table in ruled:
        _, top, _, bottom = table.bbox
        band = page.crop((page.bbox[0], max(top - 1, page.bbox[1]), page.bbox[2], min(bottom + 1, page.bbox[3])))
        alone += band.find_tables(closed_sides(band))
    return tuple(
        [captioned(named(page, table, mixed), caption(page, table, found), rows) for table in in_reading_order(found) if not cut_short(page, table)]
        for found in (ruled, page.find_tables(closed_sides(page)), alone)
    )
