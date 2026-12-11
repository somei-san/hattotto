import { test, expect, placeCaret, getContent, enterEdit, injectNoteMock } from "./fixtures";

// ⌘A（付箋の本文を全選択）と ⌘W（付箋をゴミ箱へ移す）。どちらも document の keydown で拾う
// ショートカット（src/note.js の selectAllNote と末尾のハンドラ）。

function selectionText(page: import("@playwright/test").Page) {
  return page.evaluate(() => window.getSelection()!.toString());
}

test.describe("⌘A は付箋の本文を全選択する", () => {
  test("複数行の本文が装飾込みで全選択され、続く Backspace で空になる", async ({ openNote }) => {
    const page = await openNote({ content: "line1\n**bold** and *it*\n- item" });
    await placeCaret(page, 0, 2);

    await page.keyboard.press("Meta+a");

    const text = await selectionText(page);
    for (const part of ["line1", "bold", "it", "item"]) expect(text).toContain(part);

    await page.keyboard.press("Backspace");
    await expect.poll(() => getContent(page)).toBe("");
  });

  test("空の付箋では選択を作らない", async ({ openNote }) => {
    const page = await openNote({ content: "" });
    await enterEdit(page);

    await page.keyboard.press("Meta+a");

    expect(await selectionText(page)).toBe("");
    expect(await page.evaluate(() => window.getSelection()!.isCollapsed)).toBe(true);
  });

  test("画像を含む本文でも前後のテキストが選択され、画像の選択状態は解除される", async ({ openNote }) => {
    const page = await openNote({ content: "head\n![](images/00000000-0000-4000-8000-000000000001.png)\ntail" });
    await placeCaret(page, 1); // 画像行にキャレットを置くと画像が選択状態になる
    await expect(page.locator("#markdown-view .img-selected")).toHaveCount(1);

    await page.keyboard.press("Meta+a");

    const text = await selectionText(page);
    expect(text).toContain("head");
    expect(text).toContain("tail");
    await expect(page.locator("#markdown-view .img-selected")).toHaveCount(0);
  });

  test("⌘⇧A のような修飾の組み合わせ違いでは反応しない", async ({ openNote }) => {
    const page = await openNote({ content: "abc\ndef" });
    await placeCaret(page, 0, 1);

    await page.keyboard.press("Meta+Shift+a");

    expect(await selectionText(page)).toBe("");
  });
});

// 以前の ⌘W はウィンドウを閉じるだけで、付箋がゴミ箱にも入らず見えなくなった（#113）。
// 削除ボタンと同じく、入力中の本文を保存してから delete_note を呼ぶ
async function openCapturingNote(browser: import("@playwright/test").Browser, path = "/note.html?id=test-note-id") {
  const ctx = await browser.newContext({ viewport: { width: 300, height: 350 } });
  const page = await ctx.newPage();
  await injectNoteMock(page, { content: "abc" }, {}, { captureInvokes: true });
  await page.goto(path);
  await page.waitForLoadState("networkidle");
  await page.evaluate(() => { (window as any).__captured_invokes.length = 0; });
  return { ctx, page };
}

function capturedCmds(page: import("@playwright/test").Page) {
  return page.evaluate(() => (window as any).__captured_invokes.map((c: any) => c.cmd) as string[]);
}

test.describe("⌘W は付箋をゴミ箱へ移す", () => {
  test("⌘W で delete_note が呼ばれ、ウィンドウを閉じるだけにはしない", async ({ browser }) => {
    const { ctx, page } = await openCapturingNote(browser);
    await placeCaret(page, 0, 1);

    await page.keyboard.press("Meta+w");

    await expect.poll(() => capturedCmds(page)).toContain("delete_note");
    expect(await page.evaluate(() => (window as any).__closeWasCalled)).toBeUndefined();
    await ctx.close();
  });

  test("書き途中の本文を保存してから delete_note を呼ぶ", async ({ browser }) => {
    const { ctx, page } = await openCapturingNote(browser);
    await placeCaret(page, 0, 3);
    await page.keyboard.type("d");

    await page.keyboard.press("Meta+w");

    await expect.poll(() => capturedCmds(page)).toContain("delete_note");
    const calls = await page.evaluate(() => (window as any).__captured_invokes as { cmd: string; args: any }[]);
    const saveIdx = calls.findIndex((c) => c.cmd === "update_note_content" && c.args.content === "abcd");
    expect(saveIdx).toBeGreaterThanOrEqual(0);
    expect(saveIdx).toBeLessThan(calls.findIndex((c) => c.cmd === "delete_note"));
    await ctx.close();
  });

  test("Ctrl+W では付箋を消さない", async ({ browser }) => {
    const { ctx, page } = await openCapturingNote(browser);
    await placeCaret(page, 0, 3);

    await page.keyboard.press("Control+w");
    // 「何も起きない」ことを見るので、invoke が走るなら走り終える程度に待つ
    await page.waitForTimeout(300);

    expect(await capturedCmds(page)).not.toContain("delete_note");
    expect(await page.evaluate(() => (window as any).__closeWasCalled)).toBeUndefined();
    await ctx.close();
  });

  test("⌘W の押しっぱなし（キーリピート）では delete_note を重ねて呼ばない", async ({ browser }) => {
    const { ctx, page } = await openCapturingNote(browser);
    await placeCaret(page, 0, 1);

    await page.keyboard.down("Meta");
    await page.keyboard.down("w");
    await page.evaluate(() => {
      for (let i = 0; i < 3; i++) {
        document.activeElement!.dispatchEvent(
          new KeyboardEvent("keydown", { key: "w", metaKey: true, repeat: true, bubbles: true, cancelable: true }),
        );
      }
    });
    await page.keyboard.up("w");
    await page.keyboard.up("Meta");

    await expect.poll(() => capturedCmds(page)).toContain("delete_note");
    await page.waitForTimeout(300);
    expect((await capturedCmds(page)).filter((c) => c === "delete_note")).toHaveLength(1);
    await ctx.close();
  });

  test("IME 変換中の ⌘W では付箋を消さない", async ({ browser }) => {
    const { ctx, page } = await openCapturingNote(browser);
    await placeCaret(page, 0, 3);
    await page.evaluate(() =>
      document.getElementById("markdown-view")!
        .dispatchEvent(new CompositionEvent("compositionstart", { bubbles: true })),
    );

    await page.keyboard.press("Meta+w");
    await page.waitForTimeout(300);

    expect(await capturedCmds(page)).not.toContain("delete_note");
    expect(await page.evaluate(() => (window as any).__closeWasCalled)).toBeUndefined();
    await ctx.close();
  });

  test("修飾なしの w は文字として入力され、付箋は消えない", async ({ openNote }) => {
    const page = await openNote({ content: "abc" });
    await placeCaret(page, 0, 3);

    await page.keyboard.press("w");

    await expect.poll(() => getContent(page)).toBe("abcw");
    expect(await page.evaluate(() => (window as any).__closeWasCalled)).toBeUndefined();
  });

  test("設定画面のプレビューでは ⌘W でウィンドウを閉じるだけ", async ({ browser }) => {
    const { ctx, page } = await openCapturingNote(
      browser,
      // serve は /note.html → /note のリダイレクトでクエリを落とすので /note を直接開く（note-preview-e2e と同じ）
      "/note?preview=1&zoom=100&color=yellow&opacity=100&hold=0",
    );

    await page.keyboard.press("Meta+w");

    await expect.poll(() => page.evaluate(() => (window as any).__closeWasCalled === true)).toBe(true);
    expect(await capturedCmds(page)).not.toContain("delete_note");
    await ctx.close();
  });
});
