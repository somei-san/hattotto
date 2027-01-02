import { test, expect } from "./fixtures";

test.describe("設定画面の dirty チェック", () => {
  test("初期状態 → 保存ボタンが無効", async ({ openSettings }) => {
    const page = await openSettings();
    await expect(page.locator("#save-btn")).toBeDisabled();
  });

  test("カラー変更 → 保存ボタンが有効化", async ({ openSettings }) => {
    const page = await openSettings();
    await expect(page.locator("#save-btn")).toBeDisabled();

    // 別の色を選択
    await page.click('.color-dot[data-color="blue"]');
    await expect(page.locator("#save-btn")).toBeEnabled();
  });

  test("カラーを変更してから元に戻す → 保存ボタンが無効に戻る", async ({ openSettings }) => {
    const page = await openSettings();

    // blue に変更
    await page.click('.color-dot[data-color="blue"]');
    await expect(page.locator("#save-btn")).toBeEnabled();

    // yellow に戻す（デフォルト）
    await page.click('.color-dot[data-color="yellow"]');
    await expect(page.locator("#save-btn")).toBeDisabled();
  });

  test("透過度スライダー変更 → 保存ボタンが有効化", async ({ openSettings }) => {
    const page = await openSettings();
    await expect(page.locator("#save-btn")).toBeDisabled();

    // スライダーを操作
    await page.locator("#opacity-slider").fill("50");
    await expect(page.locator("#save-btn")).toBeEnabled();
  });

  test("新しい付箋のズームを変えて保存 → update_settings に defaultZoom が渡る", async ({ openSettings }) => {
    const page = await openSettings();
    await expect(page.locator("#save-btn")).toBeDisabled();

    await page.locator("#default-zoom-slider").fill("130");
    await expect(page.locator("#default-zoom-value")).toHaveText("130%");
    await expect(page.locator("#save-btn")).toBeEnabled();
    await page.click("#save-btn");

    const calls = await page.evaluate(() => (window as any).__captured_invokes);
    const call = calls.find((c: any) => c.cmd === "update_settings");
    expect(call.args.defaultZoom).toBe(130);
  });

  test("10 刻みでない default_zoom を読む → スライダーが丸めた値で表示し、dirty にならない", async ({ openSettings }) => {
    const page = await openSettings({ default_zoom: 123 });

    await expect(page.locator("#default-zoom-slider")).toHaveValue("120");
    await expect(page.locator("#default-zoom-value")).toHaveText("120%");
    await expect(page.locator("#save-btn")).toBeDisabled();
  });

  test("トグル変更 → 保存ボタンが有効化", async ({ openSettings }) => {
    const page = await openSettings();
    await expect(page.locator("#save-btn")).toBeDisabled();

    // 前面表示トグルを切り替え（input は display:none なので隣接する .toggle-track をクリック）
    await page.locator("#bring-all-toggle + .toggle-track").click();
    await expect(page.locator("#save-btn")).toBeEnabled();
  });

  test("保存ボタンクリック → ウィンドウが閉じる（closeが呼ばれる）", async ({ openSettings }) => {
    const page = await openSettings();

    // 変更を加えて保存ボタンを有効化
    await page.click('.color-dot[data-color="green"]');
    await expect(page.locator("#save-btn")).toBeEnabled();

    // 保存
    await page.click("#save-btn");

    // close が呼ばれたことを確認
    await expect.poll(
      () => page.evaluate(() => (window as any).__closeWasCalled),
      { timeout: 3000 },
    ).toBe(true);
  });

  test("複数項目変更 → 1つだけ戻しても dirty のまま", async ({ openSettings }) => {
    const page = await openSettings();

    // 2つの変更を加える
    await page.click('.color-dot[data-color="pink"]');
    await page.locator("#opacity-slider").fill("60");
    await expect(page.locator("#save-btn")).toBeEnabled();

    // カラーだけ元に戻す
    await page.click('.color-dot[data-color="yellow"]');
    // opacity がまだ変更されているので dirty のまま
    await expect(page.locator("#save-btn")).toBeEnabled();
  });

  test("メニューバーアイコン表示トグル変更 → 保存ボタンが有効化", async ({ openSettings }) => {
    const page = await openSettings();
    await expect(page.locator("#save-btn")).toBeDisabled();

    await page.locator("#show-tray-toggle + .toggle-track").click();
    await expect(page.locator("#save-btn")).toBeEnabled();
  });

  test("メニューバーアイコン表示トグルを外して保存 → update_settings に showTrayIcon: false が渡る", async ({ openSettings }) => {
    const page = await openSettings();

    await page.locator("#show-tray-toggle + .toggle-track").click();
    await page.click("#save-btn");

    const calls = await page.evaluate(() => (window as any).__captured_invokes);
    const call = calls.find((c: any) => c.cmd === "update_settings");
    expect(call.args.showTrayIcon).toBe(false);
  });

  test("整列ボタン表示トグルを外して保存 → update_settings と settings-changed に false が渡る", async ({ openSettings }) => {
    const page = await openSettings();
    await expect(page.locator("#show-arrange-toggle")).toBeChecked();

    await page.locator("#show-arrange-toggle + .toggle-track").click();
    await expect(page.locator("#save-btn")).toBeEnabled();
    await page.click("#save-btn");

    const calls = await page.evaluate(() => (window as any).__captured_invokes);
    const call = calls.find((c: any) => c.cmd === "update_settings");
    expect(call.args.showArrangeButton).toBe(false);
    const events = await page.evaluate(() => (window as any).__emitted_events);
    const changed = events.find((e: any) => e.event === "settings-changed");
    expect(changed.payload.show_arrange_button).toBe(false);
  });

  test("show_arrange_button: false を読む → トグルが外れた状態で表示される", async ({ openSettings }) => {
    const page = await openSettings({ show_arrange_button: false });
    await expect(page.locator("#show-arrange-toggle")).not.toBeChecked();
    await expect(page.locator("#save-btn")).toBeDisabled();
  });

  test("書式バーのトグルを付けて保存 → update_settings と settings-changed に true が渡る", async ({ openSettings }) => {
    const page = await openSettings();
    await expect(page.locator("#show-format-bar-toggle")).not.toBeChecked();

    await page.locator("#show-format-bar-toggle + .toggle-track").click();
    await expect(page.locator("#save-btn")).toBeEnabled();
    await page.click("#save-btn");

    const calls = await page.evaluate(() => (window as any).__captured_invokes);
    const call = calls.find((c: any) => c.cmd === "update_settings");
    expect(call.args.showFormatBar).toBe(true);
    const events = await page.evaluate(() => (window as any).__emitted_events);
    const changed = events.find((e: any) => e.event === "settings-changed");
    expect(changed.payload.show_format_bar).toBe(true);
  });

  test("show_format_bar: true を読む → トグルが付いた状態で表示される", async ({ openSettings }) => {
    const page = await openSettings({ show_format_bar: true });
    await expect(page.locator("#show-format-bar-toggle")).toBeChecked();
    await expect(page.locator("#save-btn")).toBeDisabled();
  });

  test("全項目を元に戻す → 保存ボタンが無効に戻る", async ({ openSettings }) => {
    const page = await openSettings();

    // 2つの変更
    await page.click('.color-dot[data-color="pink"]');
    await page.locator("#opacity-slider").fill("60");
    await expect(page.locator("#save-btn")).toBeEnabled();

    // 全部元に戻す
    await page.click('.color-dot[data-color="yellow"]');
    await page.locator("#opacity-slider").fill("100");
    await expect(page.locator("#save-btn")).toBeDisabled();
  });
});
