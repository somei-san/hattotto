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

  // 入力の各段階に、CLI の保存（アプリ側）と知らせの到着（付箋側）を割り込ませた並びをすべて試す。
  // 全体を 1 回の evaluate の中で進めるので、300ms の自動保存も含めて実時間のタイマーは割り込まず、
  // 毎回同じ順序で動く（段階の間はマイクロタスクだけを挟む）
  for (const [name, line, expected] of [
    ["チェックする項目そのもの", 0, "- [x] 牛乳あいとり\n- [ ] 卵"],
    ["別の項目", 1, "- [x] 牛乳\n- [ ] 卵あいとり"],
  ] as const) {
    test(`どのタイミングでチェックが届いても、入力もチェックも残る（${name}に入力中）`, async ({ browser }) => {
      const ctx = await browser.newContext({ viewport: { width: 300, height: 350 } });
      const page = await ctx.newPage();
      await injectNoteMock(page, { content: LIST });
      // 保存を受けるアプリ側の代わり。番号が合わない保存は捨てる
      // （commands.rs の update_note_content_data。Rust の単体テストで固定している）
      await page.addInitScript((content) => {
        const app = { content, rev: 0 };
        (window as any).__app = app;
        const core = (window as any).__TAURI__.core;
        const invoke = core.invoke;
        core.invoke = (cmd: string, args: any) => {
          if (cmd === "update_note_content" && args.rev === app.rev) app.content = args.content;
          return invoke(cmd, args);
        };
      }, LIST);
      await page.goto("/note.html?id=test-note-id");
      await page.waitForLoadState("networkidle");

      const result = await page.evaluate(async ({ list, line, expected }) => {
        const w = window as any;
        const app = w.__app;
        const view = document.getElementById("markdown-view")!;
        const compose = (type: string, data = "") =>
          view.dispatchEvent(new CompositionEvent(type, { bubbles: true, data }));
        const type = (data: string) => view.dispatchEvent(
          new InputEvent("beforeinput", { inputType: "insertText", data, bubbles: true, cancelable: true }));
        const steps = [
          () => type("あ"),
          () => w.flushContent(),
          () => type("い"),
          () => compose("compositionstart"),
          () => {
            const node = document.createTextNode("とr");
            window.getSelection()!.getRangeAt(0).insertNode(node);
            window.getSelection()!.collapse(node, 2);
          },
          () => compose("compositionend", "とり"),
          () => w.flushContent(),
        ];
        const cliSaves = (edit: (content: string) => string) => {
          const base = app.content;
          app.content = edit(base);
          app.rev += 1;
          return { base, content: app.content, rev: app.rev };
        };
        const deliver = (payload: unknown) => {
          for (const handler of w.__appWindowListeners["note-content-edited"]) handler({ payload });
        };

        const failures: unknown[] = [];
        let cases = 0;
        for (let saved = 0; saved <= steps.length; saved++) {
          for (let delivered = saved; delivered <= steps.length; delivered++) {
            deliver(cliSaves(() => list));
            if (w.getRawContent() !== list) throw new Error("前の並びから戻せていない");
            w.placeCaretAtRaw(line, null);
            let payload;
            for (let i = 0; i <= steps.length; i++) {
              if (i === saved) payload = cliSaves((content) => content.replace("- [ ] 牛乳", "- [x] 牛乳"));
              if (i === delivered) deliver(payload);
              steps[i]?.();
              await Promise.resolve();
            }
            cases++;
            const actual = { note: w.getRawContent(), app: app.content };
            if (actual.note !== expected || actual.app !== expected) failures.push({ saved, delivered, ...actual });
          }
        }
        return { cases, failures };
      }, { list: LIST, line, expected });

      expect(result).toEqual({ cases: 36, failures: [] });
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
