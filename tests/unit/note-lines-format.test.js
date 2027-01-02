const { test, describe } = require("node:test");
const assert = require("node:assert/strict");

global.escapeHtml = require("../../src/utils.js").escapeHtml;
const markdown = require("../../src/markdown.js");
Object.assign(global, markdown);
const { lineFormatOf, setLineFormat, inlineFormatsAt, setInlineFormat } = require("../../src/note-lines.js");

/** `[` と `]` で囲んだ所を選択、`|` をキャレットとして読む。 */
function parse(marked) {
  if (marked.includes("|")) return [marked.replace("|", ""), marked.indexOf("|"), marked.indexOf("|")];
  const start = marked.indexOf("[");
  const end = marked.indexOf("]") - 1;
  return [marked.replace("[", "").replace("]", ""), start, end];
}

describe("行の書式", () => {
  for (const [line, format] of [
    ["milk", null], ["  milk", null], ["# milk", "heading"], ["### milk", "heading"], ["- milk", "bullet"],
    ["  * milk", "bullet"], ["- [ ] milk", "check"], ["- [x] milk", "check"], ["2. milk", "ordered"], ["> milk", "quote"],
  ]) {
    test(`判定: "${line}"`, () => assert.equal(lineFormatOf(line), format));
  }

  for (const [line, format, expected] of [
    ["milk", "check", "- [ ] milk"], ["", "check", "- [ ] "], ["- [x] milk", "check", "- [x] milk"],
    ["- milk", "check", "- [ ] milk"], ["  - milk", "ordered", "  1. milk"], ["  - milk", "heading", "# milk"],
    ["## milk", null, "milk"], ["  > milk", null, "  milk"],
  ]) {
    test(`"${line}" → ${format}`, () => assert.equal(setLineFormat(line, format), expected));
  }
});

describe("文字の書式の判定", () => {
  for (const [marked, formats] of [
    ["a [b] c", []], ["**重要**[と]**至急**", []], ["`a`[と]`b`", []], ["*a*[と]*b*", []], ["a **[b]** c", ["bold"]], ["a [**b**] c", ["bold"]], ["***[b]***", ["bold", "italic"]],
    ["~~**[b]**~~", ["bold", "strike"]], ["`[b]`", ["code"]], ["**b|**", ["bold"]], ["**|**", ["bold"]],
    ["[**a** b **c**]", []], ["[**a *b* c**]", ["bold"]], ["- [milk]", []],
  ]) {
    test(marked, () => assert.deepEqual(inlineFormatsAt(...parse(marked)).formats.sort(), formats));
  }
});

describe("文字の書式の付け外し", () => {
  const cases = [
    ["a [b] c", "bold", true, "a **b** c"],
    ["- [milk]", "strike", true, "- ~~milk~~"],
    ["a **[b]** c", "bold", false, "a b c"],
    ["a **[b]** c", "italic", true, "a ***b*** c"],
    ["***[b]***", "bold", false, "*b*"],
    ["**[b]**", "strike", true, "~~**b**~~"],
    ["~~**[b]**~~", "bold", false, "~~b~~"],
    ["[b]", "code", true, "`b`"],
    ["**[b]**", "code", true, "**`b`**"],
    // 装飾の一部だけを選んでいるときは、装飾全体が対象
    ["**[ab] cd**", "bold", false, "ab cd"],
    ["[x **a]b** y", "bold", true, "**x ab** y"],
    ["**a b|**", "bold", false, "a b"],
    // 中にある同じ装飾は 1 つにまとめる
    ["[a **b** c]", "bold", true, "**a b c**"],
    ["[a ***b*** c]", "bold", true, "**a *b* c**"],
    ["[a **b**]", "code", true, "`a b`"],
    ["**重要**[と]**至急**", "bold", true, "**重要と至急**"],
    ["[a *b*]", "bold", true, "**a** ***b***"],
    ["[**a** ***b***]", "bold", false, "a *b*"],
    // 端の空白は含めない
    ["a [b ]c", "bold", true, "a **b** c"],
    // キャレットだけなら空の対を入れる・外す
    ["a |", "bold", true, "a ****"],
    ["a **|**", "bold", false, "a "],
  ];
  for (const [marked, format, on, expected] of cases) {
    test(`${marked} → ${on ? "+" : "-"}${format}`, () => {
      assert.equal(setInlineFormat(...parse(marked), format, on).text, expected);
    });
  }

  test("リンクの一部だけを選んでも、リンク全体に付け、もう一度で外れる", () => {
    const text = "see [docs](https://a.example/) z";
    const bold = "see **[docs](https://a.example/)** z";
    for (const [start, end] of [[4, 7], [5, 7], [6, 30], [4, 30]]) {
      const on = setInlineFormat(text, start, end, "bold", true);
      assert.equal(on.text, bold);
      assert.equal(setInlineFormat(on.text, on.start, on.end, "bold", false).text, text);
      assert.equal(setInlineFormat(text, start, end, "code", true), null);
    }
    assert.equal(setInlineFormat("[**docs**](https://a.example/)", 0, 30, "bold", false).text, "[docs](https://a.example/)");
  });

  test("裸の URL の一部だけを選んだら、URL 全体に付ける", () => {
    assert.equal(setInlineFormat("a https://b.example/c", 6, 9, "bold", true).text, "a **https://b.example/c**");
  });

  test("返す範囲は中身を指し、もう一度切り替えると元に戻る", () => {
    for (const format of ["bold", "italic", "strike", "code"]) {
      const on = setInlineFormat("a bcd e", 2, 5, format, true);
      assert.equal(on.text.slice(on.start, on.end), "bcd");
      const off = setInlineFormat(on.text, on.start, on.end, format, false);
      assert.deepEqual(off, { text: "a bcd e", start: 2, end: 5 });
    }
  });

  test("リンクや URL を含む太字も、キャレットから外せる", () => {
    const text = "**see [docs](https://a.example/) now**";
    assert.equal(setInlineFormat(text, 3, 3, "bold", false).text, "see [docs](https://a.example/) now");
    assert.equal(setInlineFormat("**https://a.example/x** z", 8, 8, "bold", false).text, "https://a.example/x z");
  });

  // 選び方と書式の全組み合わせで、見えている文字が変わらず、切り替えた書式が実際に付く・外れる
  test("どこを選んで何を切り替えても、見えている文字は変わらない", () => {
    const visible = (line) => markdown.inlineSegments(line).map((s) => s.visibleText).join("");
    let applied = 0;
    const refused = [];
    for (const line of [
      "ab cd", "**重要**と**至急**", "a *b* **c** d", "*a***b**", "~~a **b** c~~ d", "***a*** b", "`a`と`b`",
      "**a *b* c** d", "x [ab](https://a.example/) y", "**[ab](https://a.example/) c** d", "a https://b.example/ c",
      "[**a** b](https://a.example/)c", "a&b <c>", "2*3 4~5",
    ]) {
      for (let start = 0; start <= line.length; start++) {
        for (let end = start + 1; end <= line.length; end++) {
          const at = inlineFormatsAt(line, start, end);
          if (at.start === at.end) continue;
          for (const format of ["bold", "italic", "strike", "code"]) {
            const on = !at.formats.includes(format);
            const result = setInlineFormat(line, start, end, format, on);
            const label = `${line} [${start}, ${end}) ${on ? "+" : "-"}${format}`;
            if (!result) { refused.push(label); continue; }
            applied++;
            assert.equal(visible(result.text), visible(line), label);
            const after = inlineFormatsAt(result.text, result.start, result.end);
            assert.equal(after.formats.includes(format), on, label);
          }
        }
      }
    }
    // Markdown で表せない組み合わせだけが断られる
    const expected = [
      /\]\(.* \+code$/, // リンクを含むコード
      /^\*\*重要\*\*と.* \+italic$/, // 太字に挟まれた字の斜体（`****` になる）
      /^2\*3 4~5 /, // 本文に記号そのものが書いてある
    ];
    assert.deepEqual(refused.filter((label) => !expected.some((re) => re.test(label))), []);
    assert.ok(applied > 5000);
  });
});
