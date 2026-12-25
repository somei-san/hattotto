const { test, describe } = require("node:test");
const assert = require("node:assert/strict");
const { mergeContent, mapPosition } = require("../../src/merge.js");

describe("mergeContent", () => {
  const cases = [
    ["付箋側が変わっていなければ CLI の本文", "a\nb", "a\nb", "x", "x"],
    ["CLI 側が変わっていなければ付箋の本文", "a\nb", "a\nbc", "a\nb", "a\nbc"],
    ["別の行の変更は両方残る", "- [ ] a\n- [ ] b", "- [ ] a\n- [ ] bc", "- [x] a\n- [ ] b", "- [x] a\n- [ ] bc"],
    ["同じ行でも、チェックと文字の入力は両方残る", "- [ ] a", "- [ ] a 100g", "- [x] a", "- [x] a 100g"],
    ["行の追加どうしは両方残る", "a", "a\nours", "a\ntheirs", "a\ntheirs\nours"],
    ["同じ変更は 1 回だけ", "a\nb\nc", "a\nc", "a\nc", "a\nc"],
    ["付箋で消した行は、別の行のチェックで戻らない", "img\nx\n- [ ] a", "x\n- [ ] a", "img\nx\n- [x] a", "x\n- [x] a"],
    ["同じ文字を両方が書き換えたら CLI を採る", "a", "b", "c", "c"],
    ["行の途中への入力と、前の行の削除", "a\nb\nc", "a\nb\nc!", "b\nc", "b\nc!"],
    ["項目を打って改行し、次を打っている途中のチェック", "- [ ] a", "- [ ] ab\nnew", "- [x] a", "- [x] ab\nnew"],
    ["項目の前に行を足しつつ、項目も打っている途中のチェック", "- [ ] a", "new\n- [ ] ab", "- [x] a", "new\n- [x] ab"],
    ["絵文字を壊さない", "- [ ] 😀", "- [ ] 😀😁", "- [x] 😀", "- [x] 😀😁"],
  ];
  for (const [name, base, ours, theirs, expected] of cases) {
    test(name, () => assert.equal(mergeContent(base, ours, theirs), expected));
  }

  test("大きな本文でも、すぐに終わる", () => {
    const text = (mark) => Array.from({ length: 5000 }, (_, i) => `${mark}${i}`).join("\n");
    const started = Date.now();
    assert.equal(mergeContent(text("a"), `${text("a")}!`, text("b")), `${text("b")}!`);
    assert.ok(Date.now() - started < 2000);
  });
});

describe("mapPosition", () => {
  const cases = [
    ["前に行が増えたら、そのぶん下がる", "a\nb", "x\ny\na\nb", [1, 1], [3, 1]],
    ["前の行が消えたら、そのぶん上がる", "a\nb\nc", "b\nc", [2, 0], [1, 0]],
    ["後ろの変更では動かない", "a\nb", "a\nc", [0, 1], [0, 1]],
    ["同じ行のチェックでは動かない", "- [ ] abc", "- [x] abc", [0, 8], [0, 8]],
    ["行の前のほうに文字が増えたら、同じ文字についていく", "abc", "xxabc", [0, 2], [0, 4]],
    ["行ごと消えたら、残った行に収める", "a\nb\nc", "a", [2, 1], [0, 1]],
    ["全部消えても先頭に収める", "abc", "", [0, 3], [0, 0]],
  ];
  for (const [name, before, after, [line, col], [toLine, toCol]] of cases) {
    test(name, () => assert.deepEqual(mapPosition(before, after, { line, col }), { line: toLine, col: toCol }));
  }
});
