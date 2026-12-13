import type { Page } from "@playwright/test";
import { test, expect, injectNoteMock, placeCaret, getContent, getCaretPosition, commitHistory } from "./fixtures";

// コードブロックのコピーボタン（#136）。ホバーしたブロックの右上にだけボタンが出て、押すと
// フェンス行（```）を除いた中身が copy_markdown でクリップボードへ渡ることを固定する。

async function openNoteWithInvokes(
  browser: import("@playwright/test").Browser,
  content: string,
  options: { invokeErrors?: Record<string, string>; zoom?: number; opacity?: number } = {},
): Promise<Page> {
  const ctx = await browser.newContext({ viewport: { width: 300, height: 350 } });
  const page = await ctx.newPage();
  await injectNoteMock(page, { content, zoom: options.zoom ?? 100 }, { opacity: options.opacity ?? 100 }, {
    captureInvokes: true,
    invokeErrors: options.invokeErrors,
  });
  await page.goto("/note.html?id=test-note-id");
  await page.waitForLoadState("networkidle");
  return page;
}

function copiedTexts(page: Page): Promise<string[]> {
  return page.evaluate(() =>
    ((window as any).__captured_invokes as { cmd: string; args: any }[])
      .filter((c) => c.cmd === "copy_markdown")
      .map((c) => c.args.text),
  );
}

const button = (page: Page) => page.locator("#codeblock-copy");

async function hoverBlock(page: Page, index = 0) {
  const pre = page.locator("#markdown-view pre.md-codeblock").nth(index);
  const box = (await pre.boundingBox())!;
  await page.mouse.move(box.x + 10, box.y + box.height / 2);
  return box;
}

const expectShown = (page: Page) => expect(button(page)).toHaveClass(/visible/);
const expectHidden = (page: Page) => expect(button(page)).not.toHaveClass(/visible/);

test.describe("コードブロックのコピーボタン", () => {
  test("ホバーしていないときは出ず、ホバーするとブロックの右上に出る", async ({ browser }) => {
    const page = await openNoteWithInvokes(browser, "text\n```\nfoo\n```");
    await expectHidden(page);

    const box = await hoverBlock(page);
    await expectShown(page);
    const btn = (await button(page).boundingBox())!;
    // ブロックの右上の角の内側に収まる
    expect(btn.x).toBeGreaterThan(box.x + box.width / 2);
    expect(btn.x + btn.width).toBeLessThanOrEqual(box.x + box.width + 0.5);
    expect(btn.y).toBeGreaterThanOrEqual(box.y - 0.5);
    expect(btn.y).toBeLessThan(box.y + 10);

    // ブロックの外（通常の行）へ移ると隠れる
    const line = (await page.locator('#markdown-view [data-line="0"]').boundingBox())!;
    await page.mouse.move(line.x + 5, line.y + line.height / 2);
    await expectHidden(page);
  });

  test("押すとフェンス行を除いた中身をコピーし、チェックマークに変わる", async ({ browser }) => {
    const page = await openNoteWithInvokes(browser, "前\n```\nconst a = 1;\n\nconsole.log(a);\n```\n後");
    await hoverBlock(page);
    await button(page).click();
    await expect.poll(() => copiedTexts(page)).toEqual(["const a = 1;\n\nconsole.log(a);"]);
    await expect(button(page)).toHaveClass(/copied/);
    // 一定時間で元のアイコンに戻る
    await expect(button(page)).not.toHaveClass(/copied/, { timeout: 3000 });
  });

  test("複数のブロックでは、ホバーしているブロックの中身をコピーする", async ({ browser }) => {
    const page = await openNoteWithInvokes(browser, "```\nfirst\n```\n\n```\nsecond\n```");
    await hoverBlock(page, 1);
    await button(page).click();
    await expect.poll(() => copiedTexts(page)).toEqual(["second"]);
  });

  test("押しても内容・キャレット位置は変わらない", async ({ browser }) => {
    const content = "```\nfoo\nbar\n```\nafter";
    const page = await openNoteWithInvokes(browser, content);
    await placeCaret(page, 4, 2);
    const before = await getCaretPosition(page);
    await hoverBlock(page);
    await button(page).click();
    await expect.poll(() => copiedTexts(page)).toEqual(["foo\nbar"]);
    expect(await getCaretPosition(page)).toEqual(before);
    expect(await page.evaluate(() => document.activeElement?.id)).toBe("markdown-view");
    expect(await page.evaluate(() => (window as any).getRawContent())).toBe(content);
    // 押した直後もそのまま入力を続けられる
    await page.keyboard.type("X", { delay: 10 });
    expect(await getContent(page)).toBe("```\nfoo\nbar\n```\nafXter");
  });

  test("ボタンは描画 DOM に入らず、全選択してコピーしたテキストに混ざらない", async ({ browser }) => {
    const page = await openNoteWithInvokes(browser, "```\nfoo\n```");
    await hoverBlock(page);
    await expectShown(page);
    expect(await page.evaluate(() => document.querySelector("#markdown-view #codeblock-copy"))).toBeNull();
    await placeCaret(page, 1, 0);
    await page.keyboard.press("ControlOrMeta+a");
    // WebKit は選択の後ろに描画される要素があると toString() の末尾に改行を足すので、ボタンの
    // DOM 上の置き場所でここが崩れないことも見る
    expect(await page.evaluate(() => window.getSelection()?.toString())).toBe("foo");
    const plain = await page.evaluate(() => {
      const dt = new DataTransfer();
      document.dispatchEvent(new ClipboardEvent("copy", { bubbles: true, cancelable: true, clipboardData: dt }));
      return dt.getData("text/plain");
    });
    expect(plain).toBe("```\nfoo\n```");
  });

  test("中身の無いブロックには出さない", async ({ browser }) => {
    const page = await openNoteWithInvokes(browser, "text\n```\n\n```");
    await hoverBlock(page);
    await expectHidden(page);
  });

  test("ホバー中にズームを変えると隠れる", async ({ browser }) => {
    const page = await openNoteWithInvokes(browser, "text\n```\nfoo\n```");
    await hoverBlock(page);
    await expectShown(page);
    await page.evaluate(() => (window as any).changeZoom(20));
    await expectHidden(page);
  });

  test("ホバー中に undo でブロックが動いたら、ボタンも動いたブロックの右上へ合わせ直す", async ({ browser }) => {
    const page = await openNoteWithInvokes(browser, "```\nfoo\n```");
    // ブロックの上に行を足してから、ブロックへホバーして undo（行が消えてブロックが上へ動く）
    await placeCaret(page, 0, 0);
    await page.keyboard.press("Enter");
    await page.keyboard.type("above", { delay: 10 });
    await commitHistory(page);
    await hoverBlock(page);
    await expectShown(page);
    await page.evaluate(() => {
      (window as any).__globalListeners["edit-history"]?.forEach((fn: any) => fn({ payload: "undo" }));
    });
    await expect.poll(() => page.evaluate(() => (window as any).getRawContent())).toBe("```\nfoo\n```");
    await expectShown(page);
    const box = (await page.locator("#markdown-view pre.md-codeblock").boundingBox())!;
    const btn = (await button(page).boundingBox())!;
    expect(btn.y).toBeGreaterThanOrEqual(box.y - 0.5);
    expect(btn.y).toBeLessThan(box.y + 10);
    await button(page).click();
    await expect.poll(() => copiedTexts(page)).toEqual(["foo"]);
  });

  test("ブロックが作り直されても、同じ位置のブロックをコピーする", async ({ browser }) => {
    const page = await openNoteWithInvokes(browser, "```\nfoo\n```");
    await hoverBlock(page);
    await expectShown(page);
    // IME 確定のように、クリックより先にブロックが描き直された状況を作る
    await page.evaluate(() => {
      const pre = document.querySelector("#markdown-view pre.md-codeblock")!;
      pre.replaceWith(pre.cloneNode(true));
    });
    await button(page).click();
    await expect.poll(() => copiedTexts(page)).toEqual(["foo"]);
  });

  test("付箋の透過度に合わせて透ける", async ({ browser }) => {
    const page = await openNoteWithInvokes(browser, "```\nfoo\n```", { opacity: 60 });
    await hoverBlock(page);
    await expectShown(page);
    await expect.poll(() => button(page).evaluate((el) => getComputedStyle(el).opacity)).toBe("0.6");
  });

  test("ズームしてもブロックの右上に出る", async ({ browser }) => {
    const page = await openNoteWithInvokes(browser, "text\n```\nfoo\nbar\n```", { zoom: 150 });
    const box = await hoverBlock(page);
    const btn = (await button(page).boundingBox())!;
    expect(btn.x).toBeGreaterThan(box.x + box.width / 2);
    expect(btn.x + btn.width).toBeLessThanOrEqual(box.x + box.width + 0.5);
    expect(btn.y).toBeGreaterThanOrEqual(box.y - 0.5);
    expect(btn.y).toBeLessThan(box.y + 10);
    await button(page).click();
    await expect.poll(() => copiedTexts(page)).toEqual(["foo\nbar"]);
  });

  test("スクロールすると隠れる", async ({ browser }) => {
    const filler = Array.from({ length: 30 }, (_, i) => `line ${i}`).join("\n");
    const page = await openNoteWithInvokes(browser, "```\nfoo\n```\n" + filler);
    await hoverBlock(page);
    await expectShown(page);
    await page.evaluate(() => {
      const view = document.getElementById("markdown-view")!;
      view.scrollTop = 40;
      view.dispatchEvent(new Event("scroll"));
    });
    await expectHidden(page);
  });

  test("コピーに失敗したらトーストを出し、チェックマークにはしない", async ({ browser }) => {
    const page = await openNoteWithInvokes(browser, "```\nfoo\n```", {
      invokeErrors: { copy_markdown: "clipboard unavailable" },
    });
    await hoverBlock(page);
    await button(page).click();
    await expect(page.locator(".toast")).toHaveText("コードのコピーに失敗しました");
    await expect(button(page)).not.toHaveClass(/copied/);
  });
});
