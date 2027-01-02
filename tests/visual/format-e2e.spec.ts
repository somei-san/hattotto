import {
  test, expect, getContent, placeCaret, selectMarkdownRange, settleSelection, getCaretPosition, commitHistory,
  injectNoteMock,
} from "./fixtures";
import type { Page } from "@playwright/test";

const BAR = { show_format_bar: true };
const bar = (page: Page) => page.locator("#format-bar");
const button = (page: Page, format: string) => page.locator(`#format-bar [data-format="${format}"]`);

/** バーが出た直後のクリックは無視される（note.js の FORMAT_BAR_GUARD_MS）ので、その間を置いて押す。 */
async function press(page: Page, format: string) {
  await page.waitForTimeout(320);
  await button(page, format).click();
}

const select = (page: Page, line: number, from: number, toLine: number, to: number) =>
  settleSelection(page, () => selectMarkdownRange(page, line, from, toLine, to));

const selectedText = (page: Page) => page.evaluate(() => window.getSelection()!.toString());

const pickFromMenu = (page: Page, format: string) => page.evaluate((payload) => {
  (window as any).__appWindowListeners["ctx-format"][0]({ payload });
}, format);

test.describe("書式バーの表示", () => {
  test("はじめは出ない", async ({ openNote }) => {
    const page = await openNote({ content: "milk" });
    await expect(bar(page)).toBeHidden();
  });

  test("設定でオンにすると、付箋の下端に出て、全部のボタンが収まる", async ({ openNote }) => {
    const page = await openNote({ content: "milk" }, BAR);
    await expect(bar(page)).toBeVisible();
    const [box, content, note] = await Promise.all(
      ["#format-bar", ".content", "#note"].map((s) => page.locator(s).boundingBox()),
    );
    expect(box!.y + box!.height).toBeCloseTo(note!.y + note!.height, 0);
    expect(content!.y + content!.height).toBeCloseTo(box!.y, 0);
    await page.setViewportSize({ width: 280, height: 320 });
    expect(await bar(page).evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
  });

  test("最小の付箋では、横に送って最後のボタンを押せる", async ({ openNote }) => {
    const page = await openNote({ content: "milk" }, BAR);
    await page.setViewportSize({ width: 200, height: 150 });
    await select(page, 0, 0, 0, 4);
    await press(page, "code");
    expect(await getContent(page)).toBe("`milk`");
  });

  test("別の付箋へ移ると消え、戻ると出る。出た直後の同じクリックでは書式が付かない", async ({ openNote }) => {
    const page = await openNote({ content: "milk" }, BAR);
    await placeCaret(page, 0, 0);
    await page.evaluate(() => window.dispatchEvent(new Event("blur")));
    await expect(bar(page)).toBeHidden();

    await page.evaluate(() => {
      window.dispatchEvent(new Event("focus"));
      (document.querySelector('[data-format="heading"]') as HTMLElement).click();
    });
    await expect(bar(page)).toBeVisible();
    expect(await getContent(page)).toBe("milk");
  });

  test("設定を変えると、開いている付箋にすぐ反映される", async ({ openNote }) => {
    const page = await openNote({ content: "milk" });
    await page.evaluate(() => {
      (window as any).__globalListeners["settings-changed"]
        .forEach((fn: any) => fn({ payload: { show_format_bar: true, resolved_language: "ja" } }));
    });
    await expect(bar(page)).toBeVisible();
  });
});

test.describe("書式バーで付け外しする", () => {
  for (const [format, expected] of [
    ["heading", "# milk"], ["bold", "**milk**"], ["italic", "*milk*"], ["strike", "~~milk~~"], ["bullet", "- milk"],
    ["check", "- [ ] milk"], ["ordered", "1. milk"], ["quote", "> milk"], ["code", "`milk`"],
  ]) {
    test(`${format}: 押すと付き、選択が残り、もう一度押すと外れる`, async ({ openNote }) => {
      const page = await openNote({ content: "milk" }, BAR);
      await select(page, 0, 0, 0, 4);

      await press(page, format);
      expect(await getContent(page)).toBe(expected);
      await expect(button(page, format)).toHaveAttribute("aria-pressed", "true");
      expect(await selectedText(page)).toBe("milk");

      await button(page, format).click();
      expect(await getContent(page)).toBe("milk");
      await expect(button(page, format)).toHaveAttribute("aria-pressed", "false");
    });
  }

  test("太字と取り消し線を重ね、太字だけ外せる", async ({ openNote }) => {
    const page = await openNote({ content: "- milk 2" }, BAR);
    await select(page, 0, 0, 0, 4);
    await press(page, "bold");
    await button(page, "strike").click();
    expect(await getContent(page)).toBe("- ~~**milk**~~ 2");
    await button(page, "bold").click();
    expect(await getContent(page)).toBe("- ~~milk~~ 2");
  });

  test("空の行のキャレットから、リストにしてそのまま打てる", async ({ openNote }) => {
    const page = await openNote({ content: "" }, BAR);
    await placeCaret(page, 0, 0);
    await press(page, "check");
    await page.keyboard.type("milk");
    expect(await getContent(page)).toBe("- [ ] milk");
  });

  test("空の行のキャレットから、太字と斜体を付けて打てる。打つ前なら取り消せる", async ({ openNote }) => {
    const page = await openNote({ content: "" }, BAR);
    await placeCaret(page, 0, 0);
    await press(page, "bold");
    await expect(button(page, "bold")).toHaveAttribute("aria-pressed", "true");
    await button(page, "bold").click();
    expect(await getContent(page)).toBe("");

    await button(page, "bold").click();
    await button(page, "italic").click();
    await page.keyboard.type("milk");
    expect(await getContent(page)).toBe("***milk***");
  });

  test("リンクの一部だけを選んで太字にすると、リンク全体に付いて外せる", async ({ openNote }) => {
    const page = await openNote({ content: "see [docs](https://a.example/) z" }, BAR);
    await select(page, 0, 4, 0, 6);
    await press(page, "bold");
    expect(await getContent(page)).toBe("see **[docs](https://a.example/)** z");
    expect(await selectedText(page)).toBe("docs");
    await button(page, "bold").click();
    expect(await getContent(page)).toBe("see [docs](https://a.example/) z");
  });

  test("空白だけを選んで押しても、何も変わらない", async ({ openNote }) => {
    const page = await openNote({ content: "aa bb" }, BAR);
    await select(page, 0, 2, 0, 3);
    await press(page, "bold");
    expect(await getContent(page)).toBe("aa bb");
  });

  test("行の途中のキャレットは、行の書式を変えても同じ文字のところに残る", async ({ openNote }) => {
    const page = await openNote({ content: "- milk" }, BAR);
    await placeCaret(page, 0, 4); // "mi|lk"
    await press(page, "check");
    expect(await getContent(page)).toBe("- [ ] milk");
    expect(await getCaretPosition(page)).toEqual({ line: 0, col: 8 });
  });

  test("太字の中のキャレットで押すと、太字が外れる", async ({ openNote }) => {
    const page = await openNote({ content: "a **milk** b" }, BAR);
    await settleSelection(page, () => placeCaret(page, 0, 6));
    await expect(button(page, "bold")).toHaveAttribute("aria-pressed", "true");
    await press(page, "bold");
    expect(await getContent(page)).toBe("a milk b");
    expect(await getCaretPosition(page)).toEqual({ line: 0, col: 4 });
  });

  test("本文にキャレットが無いときは、最後の行に付ける", async ({ openNote }) => {
    const page = await openNote({ content: "milk\negg" }, BAR);
    await press(page, "bullet");
    expect(await getContent(page)).toBe("milk\n- egg");
  });

  test("複数行: 空行とコードブロックを除いて付け、undo 1 手で戻る", async ({ openNote }) => {
    const content = "milk\n\n- egg\n```\ncode\n```\nrice";
    const page = await openNote({ content }, BAR);
    await select(page, 0, 0, 6, 4);
    await press(page, "check");
    expect(await getContent(page)).toBe("- [ ] milk\n\n- [ ] egg\n```\ncode\n```\n- [ ] rice");
    await button(page, "bold").click();
    expect(await getContent(page)).toBe("- [ ] **milk**\n\n- [ ] **egg**\n```\ncode\n```\n- [ ] **rice**");

    await commitHistory(page);
    await page.evaluate(() => (window as any).performUndo());
    await page.evaluate(() => (window as any).performUndo());
    expect(await getContent(page)).toBe(content);
  });

  test("コードブロックの中では押せない", async ({ openNote }) => {
    const page = await openNote({ content: "```\ncode\n```\n" }, BAR);
    await settleSelection(page, () => placeCaret(page, 1, 2));
    await expect(button(page, "bold")).toBeDisabled();
  });

  test("⌘A で全部選んだときのコピーに、バーの文字が混ざらない", async ({ openNote }) => {
    const page = await openNote({ content: "milk\negg" }, BAR);
    await page.evaluate(() => (window as any).selectAllNote());
    expect(await selectedText(page)).toBe("milk\negg");
  });
});

test.describe("右クリックの「書式」", () => {
  /** line 行目の文字の上を右クリックする。 */
  const openMenu = (page: Page, line: number) =>
    page.locator(`#markdown-view [data-line="${line}"]`).click({ button: "right", position: { x: 24, y: 10 } });

  test("選択の上で開いて選ぶと、選択に付く", async ({ openNote }) => {
    const page = await openNote({ content: "- milk" });
    await select(page, 0, 0, 0, 4);
    await openMenu(page, 0);
    await pickFromMenu(page, "bold");
    expect(await getContent(page)).toBe("- **milk**");
  });

  test("別の行を右クリックすると、その行に付く", async ({ openNote }) => {
    const page = await openNote({ content: "milk\negg" });
    await settleSelection(page, () => placeCaret(page, 0, 0));
    await openMenu(page, 1);
    await pickFromMenu(page, "check");
    expect(await getContent(page)).toBe("milk\n- [ ] egg");
  });

  test("メニューを開いている間に選択が外れても、開いたときの選択に付く", async ({ openNote }) => {
    const page = await openNote({ content: "milk 2" });
    await select(page, 0, 0, 0, 4);
    await openMenu(page, 0);
    await page.evaluate(() => window.getSelection()!.removeAllRanges());
    await pickFromMenu(page, "bold");
    expect(await getContent(page)).toBe("**milk** 2");
  });

  test("本文の外で開いたメニューからは付かない", async ({ openNote }) => {
    const page = await openNote({ content: "milk" });
    await select(page, 0, 0, 0, 4);
    await page.locator("#titlebar").click({ button: "right" });
    await pickFromMenu(page, "bold");
    expect(await getContent(page)).toBe("milk");
  });

  test("付いている書式と、付けられる所かどうかがメニューに渡る", async ({ page }) => {
    await injectNoteMock(page, { content: "- **milk**\n```\ncode\n```\n" }, {}, { captureInvokes: true });
    await page.goto("/note.html?id=test-note-id");
    await expect(page.locator('#markdown-view [data-line="0"]')).toBeVisible();
    const formats = () => page.evaluate(() => (window as any).__captured_invokes
      .filter((c: any) => c.cmd === "show_context_menu").map((c: any) => c.args.format));

    await openMenu(page, 0);
    await expect.poll(formats).toEqual([{ enabled: true, active: ["bullet", "bold"] }]);
    await page.locator("#markdown-view pre").click({ button: "right" });
    await expect.poll(async () => (await formats())[1]).toEqual({ enabled: false, active: [] });
  });
});
