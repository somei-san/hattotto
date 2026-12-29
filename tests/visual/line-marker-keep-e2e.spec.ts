import {
  test, expect, getContent, selectMarkdownRange, placeCaret,
} from "./fixtures";
import type { Page } from "@playwright/test";

// 行頭の記号（• ☐ 等）は選択しても選ばれて見えないので、1 行の中の編集では消さない

/** 1 行の内容の先頭 length 文字を選ぶ。 */
const selectHead = (page: Page, line: number, length: number) =>
  selectMarkdownRange(page, line, 0, line, length);

const pasteText = (page: Page, text: string) => page.evaluate((t) => {
  const data = new DataTransfer();
  data.setData("text/plain", t);
  document.dispatchEvent(new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }));
}, text);

const cut = (page: Page) => page.evaluate(() => {
  const data = new DataTransfer();
  document.querySelector("#markdown-view")!.dispatchEvent(
    new ClipboardEvent("cut", { clipboardData: data, bubbles: true, cancelable: true }),
  );
  return data.getData("text/plain");
});

test.describe("行の最初の語を選んで編集しても、行頭の記号は残る", () => {
  for (const marker of ["- ", "- [ ] ", "- [x] ", "# ", "> ", "  - "]) {
    test(`打ち替え: "${marker}"`, async ({ openNote }) => {
      const page = await openNote({ content: `${marker}milk 2` });
      await selectHead(page, 0, 4);
      await page.keyboard.type("egg");
      expect(await getContent(page)).toBe(`${marker}egg 2`);
    });

    test(`削除: "${marker}"`, async ({ openNote }) => {
      const page = await openNote({ content: `${marker}milk 2` });
      await selectHead(page, 0, 4);
      await page.keyboard.press("Backspace");
      expect(await getContent(page)).toBe(`${marker} 2`);
    });
  }

  test("番号付きリスト: 語をダブルクリックして打ち替える", async ({ openNote }) => {
    const page = await openNote({ content: "1. milk 2" });
    await selectMarkdownRange(page, 0, 3, 0, 7); // 可視テキストは "1. milk 2"
    await page.keyboard.type("egg");
    expect(await getContent(page)).toBe("1. egg 2");
  });

  test("内容を全部選んで消すと空の項目が残り、もう一度消すと記号が消える", async ({ openNote }) => {
    const page = await openNote({ content: "- milk\n- egg" });
    await selectHead(page, 1, 3);
    await page.keyboard.press("Backspace");
    expect(await getContent(page)).toBe("- milk\n- ");
    await page.keyboard.press("Backspace");
    expect(await getContent(page)).toBe("- milk\n");
  });

  test("Enter: 記号を残して次の項目に分かれる", async ({ openNote }) => {
    const page = await openNote({ content: "- milk 2" });
    await selectHead(page, 0, 4);
    await page.keyboard.press("Enter");
    expect(await getContent(page)).toBe("- \n- 2");
  });

  test("日本語変換で打ち替える", async ({ openNote }) => {
    const page = await openNote({ content: "- [ ] milk 2" });
    await selectHead(page, 0, 4);
    await page.evaluate(() => {
      const view = document.querySelector("#markdown-view")!;
      view.dispatchEvent(new CompositionEvent("compositionstart", { bubbles: true }));
      view.dispatchEvent(new CompositionEvent("compositionend", { bubbles: true, data: "卵" }));
    });
    expect(await getContent(page)).toBe("- [ ] 卵 2");
  });
});

test.describe("行の最初の語のカット・ペースト", () => {
  test("⌘X は記号を残し、切り取った文字だけをクリップボードに載せる。貼り戻すと元に戻る", async ({ openNote }) => {
    const page = await openNote({ content: "- milk 2" });
    await selectHead(page, 0, 4);
    const text = await cut(page);
    expect(text).toBe("milk");
    expect(await getContent(page)).toBe("-  2");

    await placeCaret(page, 0, 0);
    await pasteText(page, text);
    expect(await getContent(page)).toBe("- milk 2");
  });

  test("記号の無い文字を貼ると、記号は残る", async ({ openNote }) => {
    const page = await openNote({ content: "- [ ] milk 2" });
    await selectHead(page, 0, 4);
    await pasteText(page, "egg");
    expect(await getContent(page)).toBe("- [ ] egg 2");
  });

  test("行頭に記号のある文字を貼ると、貼ったほうの記号になる（二重にならない）", async ({ openNote }) => {
    const page = await openNote({ content: "- milk" });
    await selectHead(page, 0, 4);
    await pasteText(page, "- egg\n- tea");
    expect(await getContent(page)).toBe("- egg\n- tea");
  });

  test("行頭が空白だけの文字を貼ると、記号は残る", async ({ openNote }) => {
    const page = await openNote({ content: "- [ ] milk 2" });
    await selectHead(page, 0, 4);
    await pasteText(page, " egg");
    expect(await getContent(page)).toBe("- [ ]  egg 2");
  });
});

test.describe("今までどおり、記号ごと消える選択", () => {
  for (const content of ["- milk", "- **milk**"]) {
    test(`1 行だけの付箋の ⌘A: "${content}"`, async ({ openNote }) => {
      const page = await openNote({ content });
      await placeCaret(page, 0, content.length - 2); // 太字は生表示になる
      await page.keyboard.press("Meta+a");
      await page.evaluate(() => new Promise(requestAnimationFrame));
      await page.keyboard.press("Backspace");
      expect(await getContent(page)).toBe("");
    });
  }

  test("空の項目で終わる行またぎ選択の Enter", async ({ openNote }) => {
    const page = await openNote({ content: "- a\n- " });
    await selectMarkdownRange(page, 0, 0, 1, 1);
    await page.keyboard.press("Enter");
    expect(await getContent(page)).toBe("");
  });
});
