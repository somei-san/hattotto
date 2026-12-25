// ── 本文の 3 方向マージ ────────────────────────────────────────
// CLI が書き換えた本文と、付箋でまだ保存していない入力を合わせるための純粋なロジック。
// DOM にもエディタの状態にも触らないため、node の単体テストから直接呼べる。
// note.html では note.js より先に読み込む。

// 最長共通部分列の表がこの大きさを超えるなら、違う部分をまとめて 1 つの変更とみなす
const MAX_DIFF_CELLS = 1_000_000;

/**
 * 配列 a を b にする変更の一覧。`{ start, end, items }` は「a の start 〜 end（end は含まない）を
 * items に置き換える」を表し、start の昇順で重ならない。
 */
function diffHunks(a, b) {
  let head = 0;
  while (head < a.length && head < b.length && a[head] === b[head]) head++;
  let aEnd = a.length;
  let bEnd = b.length;
  while (aEnd > head && bEnd > head && a[aEnd - 1] === b[bEnd - 1]) { aEnd--; bEnd--; }
  const n = aEnd - head;
  const m = bEnd - head;
  if (n === 0 && m === 0) return [];
  if (n === 0 || m === 0 || n * m > MAX_DIFF_CELLS) {
    return [{ start: head, end: aEnd, items: b.slice(head, bEnd) }];
  }

  // common[i][j] = a の i 以降と b の j 以降の最長共通部分列の長さ（head からの相対位置）
  const common = Array.from({ length: n + 1 }, () => new Uint32Array(m + 1));
  for (let i = n - 1; i >= 0; i--) {
    for (let j = m - 1; j >= 0; j--) {
      common[i][j] = a[head + i] === b[head + j]
        ? common[i + 1][j + 1] + 1
        : Math.max(common[i + 1][j], common[i][j + 1]);
    }
  }
  const hunks = [];
  let i = 0;
  let j = 0;
  while (i < n || j < m) {
    if (i < n && j < m && a[head + i] === b[head + j]) { i++; j++; continue; }
    const start = i;
    const from = j;
    while ((i < n || j < m) && !(i < n && j < m && a[head + i] === b[head + j])) {
      if (j >= m || (i < n && common[i + 1][j] >= common[i][j + 1])) i++;
      else j++;
    }
    hunks.push({ start: head + start, end: head + i, items: b.slice(head + from, head + j) });
  }
  return hunks;
}

/** a と b の、先頭と末尾で共通する文字の数 */
function affinity(a, b) {
  const max = Math.min(a.length, b.length);
  let head = 0;
  while (head < max && a[head] === b[head]) head++;
  let tail = 0;
  while (tail < max - head && a[a.length - 1 - tail] === b[b.length - 1 - tail]) tail++;
  return head + tail;
}

/**
 * 行の置き換えを 1 行ずつの変更に分け、同じ行どうしの変更を突き合わせられるようにする。
 * 行数も変わっているときは、先頭と末尾のうち似ているほうから対応づけ、余りを追加か削除にする。
 */
function splitLineHunks(lines, hunks) {
  return hunks.flatMap(({ start, end, items }) => {
    const pairs = Math.min(end - start, items.length);
    if (pairs === 0) return [{ start, end, items }];
    const fromEnd = affinity(lines[end - 1], items.at(-1)) > affinity(lines[start], items[0]);
    const lineFrom = fromEnd ? end - pairs : start;
    const itemFrom = fromEnd ? items.length - pairs : 0;
    const split = Array.from({ length: pairs }, (_, i) => ({
      start: lineFrom + i, end: lineFrom + i + 1, items: [items[itemFrom + i]],
    }));
    if (end - start === items.length) return split;
    return fromEnd
      ? [{ start, end: lineFrom, items: items.slice(0, itemFrom) }, ...split]
      : [...split, { start: start + pairs, end, items: items.slice(pairs) }];
  });
}

const hunksOverlap = (a, b) => a.start < b.end && b.start < a.end;
const sameHunk = (a, b) => a.start === b.start && a.end === b.end
  && a.items.length === b.items.length && a.items.every((item, i) => item === b.items[i]);

/** 重ならない変更は両方を残し、重なる変更は theirs を採る。1 行どうしの重なりは mergeItem で合わせる */
function mergeHunks(base, ours, theirs, mergeItem) {
  const merged = [...theirs];
  for (const mine of ours) {
    const clashes = theirs.filter((t) => sameHunk(mine, t) || hunksOverlap(mine, t));
    if (clashes.length === 0) {
      merged.push(mine);
      continue;
    }
    const [t] = clashes;
    const oneToOne = (h) => h.end - h.start === 1 && h.items.length === 1;
    if (mergeItem && oneToOne(mine) && oneToOne(t)) {
      const item = mergeItem(base[t.start], mine.items[0], t.items[0]);
      merged[merged.indexOf(t)] = { ...t, items: [item] };
    }
  }
  merged.sort((a, b) => a.start - b.start || a.end - b.end);

  const result = [];
  let pos = 0;
  for (const h of merged) {
    result.push(...base.slice(pos, h.start), ...h.items);
    pos = h.end;
  }
  result.push(...base.slice(pos));
  return result;
}

function mergeLine(base, ours, theirs) {
  const chars = [...base];
  return mergeHunks(chars, diffHunks(chars, [...ours]), diffHunks(chars, [...theirs])).join('');
}

/**
 * base から別々に変わった ours（付箋で入力中の本文）と theirs（CLI が書いた本文）を合わせる。
 * 同じところを両方が変えていれば theirs を採る（入力は undo で戻せるが、CLI は成功を返し終えている）。
 */
function mergeContent(base, ours, theirs) {
  if (ours === base) return theirs;
  if (theirs === base) return ours;
  const lines = base.split('\n');
  const hunks = (text) => splitLineHunks(lines, diffHunks(lines, text.split('\n')));
  return mergeHunks(lines, hunks(ours), hunks(theirs), mergeLine).join('\n');
}

/** oldText の位置 { line, col } が、newText ではどこに当たるかを返す */
function mapPosition(oldText, newText, { line, col }) {
  const oldLines = oldText.split('\n');
  const newLines = newText.split('\n');
  let shift = 0;
  for (const h of splitLineHunks(oldLines, diffHunks(oldLines, newLines))) {
    if (h.start > line) break;
    if (h.end <= line) {
      shift += h.items.length - (h.end - h.start);
      continue;
    }
    // 位置のある行そのものが変わっている
    const target = Math.min(h.start + shift + Math.min(line - h.start, Math.max(h.items.length - 1, 0)), newLines.length - 1);
    const before = oldLines[line];
    const after = newLines[target];
    let head = 0;
    while (head < col && before[head] === after[head]) head++;
    if (head === col) return { line: target, col };
    const tail = before.length - col;
    const sameTail = before.slice(col) === after.slice(Math.max(after.length - tail, 0));
    return { line: target, col: sameTail ? after.length - tail : Math.min(col, after.length) };
  }
  return { line: line + shift, col };
}

// ブラウザでは module が未定義なので、この行は classic script の読み込みに影響しない
if (typeof module !== 'undefined') {
  module.exports = { mergeContent, mapPosition };
}
