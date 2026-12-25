import type { Browser, Page } from "@playwright/test";
import { test, expect, injectNoteMock, getContent, placeCaret, getCaretPosition } from "./fixtures";

// CLI（`hattotto edit` / `check`）が保存した本文は、Rust から `note-content-edited` で届く。
// 開いている付箋の入力と合わさり、どちらも消えないことを固定する。

const LIST = "- [ ] 牛乳\n- [ ] 卵";
const LIST_CHECKED = "- [x] 牛乳\n- [ ] 卵";

async function open(browser: Browser, content: string, overrides: Record<string, unknown> = {}) {
  const ctx = await browser.newContext({ viewport: { width: 300, height: 350 } });
  const page = await ctx.newPage();
  await injectNoteMock(page, { content, ...overrides }, {}, { captureInvokes: true });
  await page.goto("/note.html?id=test-note-id");
  await page.waitForLoadState("networkidle");
  return { ctx, page };
}

function externalEdit(page: Page, base: string, content: string, rev = 1) {
  return page.evaluate((payload) => {
    for (const handler of (window as any).__appWindowListeners["note-content-edited"]) handler({ payload });
  }, { base, content, rev });
}

function saves(page: Page): Promise<{ content: string; rev: number }[]> {
  return page.evaluate(() => (window as any).__captured_invokes
    .filter((c: any) => c.cmd === "update_note_content")
    .map((c: any) => ({ content: c.args.content, rev: c.args.rev })));
}

test.describe("CLI による編集の取り込み", () => {
  test("チェックがその場で表示に出て、保存し直さない", async ({ browser }) => {
    const { ctx, page } = await open(browser, LIST);
    await externalEdit(page, LIST, LIST_CHECKED);

    await expect(page.locator('input[type="checkbox"]').first()).toBeChecked();
    await expect(page.locator('input[type="checkbox"]').nth(1)).not.toBeChecked();
    expect(await getContent(page)).toBe(LIST_CHECKED);
    expect(await saves(page)).toEqual([]);
    await ctx.close();
  });

  test("保存前の入力と合わせて保存し、キャレットも動かない", async ({ browser }) => {
    const { ctx, page } = await open(browser, LIST);
    await placeCaret(page, 1);
    await page.keyboard.type("abc");
    await externalEdit(page, LIST, `買い物\n${LIST_CHECKED}`);

    const merged = `買い物\n${LIST_CHECKED}abc`;
    await expect.poll(() => getContent(page)).toBe(merged);
    await expect.poll(async () => (await saves(page)).at(-1)).toEqual({ content: merged, rev: 1 });
    expect(await getCaretPosition(page)).toEqual({ line: 2, col: "- [ ] 卵abc".length });

    await page.keyboard.type("d");
    await expect.poll(() => getContent(page)).toBe(`${merged}d`);
    await ctx.close();
  });

  test("undo で CLI の編集だけが戻り、保存する番号は進んだまま", async ({ browser }) => {
    const { ctx, page } = await open(browser, LIST);
    await placeCaret(page, 1);
    await page.keyboard.type("abc");
    await externalEdit(page, LIST, LIST_CHECKED);
    await page.evaluate(() => (window as any).performUndo());

    await expect.poll(() => getContent(page)).toBe(`${LIST}abc`);
    expect((await saves(page)).at(-1)).toEqual({ content: `${LIST}abc`, rev: 1 });
    await ctx.close();
  });

  test("IME 変換中は待ち、確定した文字と合わせる", async ({ browser }) => {
    const { ctx, page } = await open(browser, LIST);
    await placeCaret(page, 1);
    const compose = (type: string, data: string) => page.evaluate(([t, d]) => {
      document.getElementById("markdown-view")!
        .dispatchEvent(new CompositionEvent(t, { data: d, bubbles: true }));
    }, [type, data]);

    await compose("compositionstart", "");
    await externalEdit(page, LIST, LIST_CHECKED);
    expect(await getContent(page)).toBe(LIST);
    await compose("compositionend", "とり");
    await expect.poll(() => getContent(page)).toBe(`${LIST_CHECKED}とり`);
    await expect(page.locator('input[type="checkbox"]').first()).toBeChecked();
    await ctx.close();
  });

  // 変換中の文字がどの行にあっても、変換を途切れさせず、確定した文字とチェックの両方が残る。
  // 実機の WebKit は変換中の文字を DOM へ直接書き込むので、テキストノードを差し込んで模擬する
  // （ime-composition-e2e.spec.ts の先頭コメント参照）
  for (const [name, line, confirmed] of [
    ["チェックする項目そのもの", 0, "- [x] 牛乳とり\n- [ ] 卵"],
    ["別の項目", 1, "- [x] 牛乳\n- [ ] 卵とり"],
  ] as const) {
    test(`変換中に CLI でチェックしても入力が残る（${name}に入力中）`, async ({ browser }) => {
      const { ctx, page } = await open(browser, LIST);
      await placeCaret(page, line);
      await page.evaluate(() => {
        document.getElementById("markdown-view")!
          .dispatchEvent(new CompositionEvent("compositionstart", { bubbles: true }));
        const range = window.getSelection()!.getRangeAt(0);
        const node = document.createTextNode("とr");
        range.insertNode(node);
        window.getSelection()!.collapse(node, 2);
        (window as any).__composingNode = node;
      });

      await externalEdit(page, LIST, LIST_CHECKED);
      // 変換中の DOM を作り直すと変換が途切れるので、触らずに待つ
      expect(await page.evaluate(() => (window as any).__composingNode.isConnected)).toBe(true);

      await page.evaluate(() => document.getElementById("markdown-view")!
        .dispatchEvent(new CompositionEvent("compositionend", { bubbles: true, data: "とり" })));
      await expect.poll(() => getContent(page)).toBe(confirmed);
      await expect(page.locator("#markdown-view")).toHaveText(/^牛乳(とり)?卵(とり)?$/);
      await expect(page.locator('input[type="checkbox"]').first()).toBeChecked();
      await expect.poll(async () => (await saves(page)).at(-1)).toEqual({ content: confirmed, rev: 1 });
      expect(await getCaretPosition(page)).toEqual({ line, col: confirmed.split("\n")[line].length });
      await ctx.close();
    });

    // こちらは合成イベントではなく、ブラウザ自身の変換処理を動かす（chromium にしか入口が無い）
    test(`ブラウザの変換処理でも入力が残る（${name}に入力中）`, async ({ browser, browserName }) => {
      test.skip(browserName !== "chromium", "変換を起こす CDP は chromium だけ");
      const { ctx, page } = await open(browser, LIST);
      const cdp = await ctx.newCDPSession(page);
      const compose = (text: string) => cdp.send("Input.imeSetComposition", {
        text, selectionStart: text.length, selectionEnd: text.length,
      });
      await placeCaret(page, line);
      await compose("t");
      await compose("と");
      await externalEdit(page, LIST, LIST_CHECKED);
      await compose("とr");
      await compose("とり");
      await expect(page.locator(`[data-line="${line}"]`).first()).toContainText("とり");
      expect(await getContent(page)).toBe(LIST);

      await cdp.send("Input.insertText", { text: "とり" });
      await expect.poll(() => getContent(page)).toBe(confirmed);
      await expect.poll(async () => (await saves(page)).at(-1)).toEqual({ content: confirmed, rev: 1 });
      await ctx.close();
    });
  }

  test("変換を取り消しても、CLI のチェックは残る", async ({ browser }) => {
    const { ctx, page } = await open(browser, LIST);
    await placeCaret(page, 1);
    await page.evaluate(() => document.getElementById("markdown-view")!
      .dispatchEvent(new CompositionEvent("compositionstart", { bubbles: true })));
    await externalEdit(page, LIST, LIST_CHECKED);
    await page.evaluate(() => document.getElementById("markdown-view")!
      .dispatchEvent(new CompositionEvent("compositionend", { bubbles: true, data: "" })));
    await expect.poll(() => getContent(page)).toBe(LIST_CHECKED);
    await ctx.close();
  });

  test("変換中に届いたまま閉じても、入力と CLI の編集の両方を保存する", async ({ browser }) => {
    const { ctx, page } = await open(browser, LIST);
    await placeCaret(page, 1);
    await page.keyboard.type("abc");
    await page.evaluate(() => document.getElementById("markdown-view")!
      .dispatchEvent(new CompositionEvent("compositionstart", { bubbles: true })));
    await externalEdit(page, LIST, LIST_CHECKED);
    await page.evaluate(() => window.dispatchEvent(new Event("beforeunload")));

    expect((await saves(page)).at(-1)).toEqual({ content: `${LIST_CHECKED}abc`, rev: 1 });
    await ctx.close();
  });

  test("画像の削除に、取り込んだ編集の番号を添える", async ({ browser }) => {
    const image = "![](images/00000000-0000-4000-8000-000000000001.png)";
    const { ctx, page } = await open(browser, `${image}\na`);
    await externalEdit(page, `${image}\na`, `${image}\nb`);
    await placeCaret(page, 0);
    await page.keyboard.press("Backspace");
    await expect.poll(() => page.evaluate(() => (window as any).__captured_invokes
      .find((c: any) => c.cmd === "delete_image")?.args.rev)).toBe(1);
    await ctx.close();
  });

  test("選択範囲は、同じ文字を選んだまま", async ({ browser }) => {
    const { ctx, page } = await open(browser, "one\ntwo");
    await page.evaluate(() => {
      const text = document.querySelector('[data-line="1"]')!.firstChild!;
      window.getSelection()!.setBaseAndExtent(text, 0, text, 3);
    });
    await page.locator("#markdown-view").evaluate((el) => (el as HTMLElement).focus({ preventScroll: true }));
    await externalEdit(page, "one\ntwo", "zero\none\ntwo");
    expect(await page.evaluate(() => window.getSelection()!.toString())).toBe("two");
    await ctx.close();
  });

  test("フォーカスもスクロール位置も奪わない", async ({ browser }) => {
    const long = Array.from({ length: 60 }, (_, i) => `line ${i}`).join("\n");
    const { ctx, page } = await open(browser, long);
    const view = page.locator("#markdown-view");
    await placeCaret(page, 0);
    await view.evaluate((el) => { el.scrollTop = 500; });
    await externalEdit(page, long, long.replace("line 0", "LINE 0"));
    expect(await view.evaluate((el) => el.scrollTop)).toBe(500);

    await page.locator("#btn-color").focus();
    await externalEdit(page, long.replace("line 0", "LINE 0"), long, 2);
    expect(await page.evaluate(() => document.activeElement!.id)).toBe("btn-color");
    await ctx.close();
  });

  test("読み込んだ本文に入っている編集は、もう一度取り込まない", async ({ browser }) => {
    const { ctx, page } = await open(browser, LIST_CHECKED, { content_rev: 3 });
    await page.locator('input[type="checkbox"]').first().click();
    await externalEdit(page, LIST, LIST_CHECKED, 3);
    expect(await getContent(page)).toBe(LIST);
    expect((await saves(page)).at(-1)).toEqual({ content: LIST, rev: 3 });
    await ctx.close();
  });
});
