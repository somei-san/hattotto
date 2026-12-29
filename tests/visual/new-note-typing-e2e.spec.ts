import { test, expect, getContent, injectNoteMock } from "./fixtures";
import type { Page } from "@playwright/test";

const activeElementId = (page: Page) => page.evaluate(() => document.activeElement?.id ?? "");

async function openEmptyNote(page: Page, query: string) {
  await injectNoteMock(page, { content: "" });
  // テスト用の serve は /note.html を /note へリダイレクトする際にクエリを落とすため、/note を直接開く
  await page.goto(`/note?id=test-note-id${query}`);
  await expect(page.locator("body")).not.toHaveClass(/note-hidden/);
}

test.describe("新しく作った付箋", () => {
  // `new=1` は src-tauri/src/window.rs の note_url が、ユーザーが作った付箋にだけ付ける
  test("クリックしなくても、そのまま打てる", async ({ page }) => {
    await openEmptyNote(page, "&new=1");

    await expect.poll(() => activeElementId(page)).toBe("markdown-view");
    await page.keyboard.type("- milk");
    await page.keyboard.press("Enter");
    await page.keyboard.type("egg");

    expect(await getContent(page)).toBe("- milk\n- egg");
  });

  test("保存済みの付箋や CLI で足した付箋を開いただけでは、キャレットを置かない", async ({ page }) => {
    await openEmptyNote(page, "");

    expect(await activeElementId(page)).not.toBe("markdown-view");
  });
});
