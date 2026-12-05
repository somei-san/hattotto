import { test, expect, injectNoteMock } from "./fixtures";
import type { Browser, Page } from "@playwright/test";

// ── 付箋が出る・消えるときの動き（#126） ─────────────────────
// 付箋ウィンドウは透明なので、ウィンドウの中身（body）をフェードさせて
// ウィンドウごと出たり消えたりして見せる。出るときは 200ms で少し拡大しながら、
// 消えるときは 150ms で少し縮小しながら。「視差効果を減らす」ではフェードだけにする。

type Motion = "reduce" | "no-preference";

async function openNote(
  browser: Browser,
  reducedMotion: Motion,
  options: { invokeDelays?: Record<string, number>; query?: string; pauseAppear?: boolean } = {},
) {
  const ctx = await browser.newContext({ viewport: { width: 300, height: 350 }, reducedMotion });
  const page = await ctx.newPage();
  // アニメーションは 200ms 以下で終わり、ポーリングでは取り逃がすので、始まった時点で記録する
  await page.addInitScript((pauseAppear) => {
    const started: unknown[] = [];
    (window as any).__bodyAnims = started;
    document.addEventListener("animationstart", (e) => {
      if (e.target !== document.body) return;
      const anim = document.body.getAnimations().find((a) => (a as CSSAnimation).animationName === e.animationName);
      const effect = anim?.effect as KeyframeEffect | undefined;
      started.push({
        name: e.animationName,
        duration: effect?.getTiming().duration,
        scales: !!effect?.getKeyframes().some((k) => k.transform && k.transform !== "none"),
      });
      if (pauseAppear && e.animationName === "note-appear") anim?.pause();
    }, true);
  }, !!options.pauseAppear);
  await injectNoteMock(page, { content: "テスト" }, {}, { invokeDelays: options.invokeDelays });
  // serve は /note.html へのクエリをリダイレクトで落とすので /note を直接開く
  await page.goto(`/note?${options.query ?? "id=test-note-id"}`);
  return { ctx, page };
}

/** body で始まった CSS アニメーションの名前・長さと、キーフレームに transform があるか（始まった順）。 */
const startedAnimations = (page: Page) => page.evaluate(() => (window as any).__bodyAnims);

/** いま body で走っている CSS アニメーションの名前。 */
const runningAnimations = (page: Page) =>
  page.evaluate(() => document.body.getAnimations().map((a) => (a as CSSAnimation).animationName));

const bodyStyle = (page: Page) =>
  page.evaluate(() => {
    const cs = getComputedStyle(document.body);
    return { opacity: cs.opacity, transform: cs.transform, className: document.body.className };
  });

/** Rust の do_delete_note が閉じる直前に送る note-vanish を発火させる。 */
const sendVanish = (page: Page) =>
  page.evaluate(() => {
    (window as any).__appWindowListeners["note-vanish"].forEach((fn: any) => fn({ payload: null }));
  });

test.describe("付箋が出るとき", () => {
  test("本文を読み込むまでは見せず、読み込んだら 200ms で少し拡大しながら出る", async ({ browser }) => {
    const { ctx, page } = await openNote(browser, "no-preference", { invokeDelays: { get_note: 400 } });

    // 空の付箋がちらっと見えないよう、本文が届くまでは透明
    await page.waitForLoadState("domcontentloaded");
    expect((await bodyStyle(page)).opacity).toBe("0");

    await expect.poll(() => startedAnimations(page)).toEqual([
      { name: "note-appear", duration: 200, scales: true },
    ]);
    await expect(page.locator("#markdown-view")).toContainText("テスト");

    await ctx.close();
  });

  test("出終わったら transform もクラスも残さない（position: fixed の基準を変えない）", async ({ browser }) => {
    const { ctx, page } = await openNote(browser, "no-preference");

    await expect.poll(() => bodyStyle(page)).toEqual({ opacity: "1", transform: "none", className: "" });
    expect(await runningAnimations(page)).toEqual([]);

    await ctx.close();
  });

  test("「視差効果を減らす」ではフェードだけで、拡大しない", async ({ browser }) => {
    const { ctx, page } = await openNote(browser, "reduce", { invokeDelays: { get_note: 200 } });

    await expect.poll(() => startedAnimations(page)).toEqual([
      { name: "note-appear-fade", duration: 200, scales: false },
    ]);
    await expect.poll(() => bodyStyle(page)).toEqual({ opacity: "1", transform: "none", className: "" });

    await ctx.close();
  });

  test("設定画面のプレビューは今までどおり自前のフェードインで出す", async ({ browser }) => {
    const { ctx, page } = await openNote(browser, "no-preference", {
      query: "preview=1&zoom=100&color=yellow&opacity=100",
    });

    await expect.poll(() => page.evaluate(() => document.body.style.opacity)).toBe("1");
    expect((await bodyStyle(page)).className).toBe("");
    expect(await startedAnimations(page)).toEqual([]);

    await ctx.close();
  });
});

test.describe("付箋が消えるとき", () => {
  test("note-vanish で 150ms かけて少し縮小しながら消え、消えたままになる", async ({ browser }) => {
    const { ctx, page } = await openNote(browser, "no-preference");
    await expect.poll(() => bodyStyle(page)).toEqual({ opacity: "1", transform: "none", className: "" });

    await sendVanish(page);

    await expect.poll(() => startedAnimations(page)).toEqual([
      { name: "note-appear", duration: 200, scales: true },
      { name: "note-vanish", duration: 150, scales: true },
    ]);
    // ウィンドウが閉じるまで（Rust 側で待つ間）見えないまま
    await expect.poll(() => bodyStyle(page).then((s) => s.opacity)).toBe("0");
    await page.waitForTimeout(300);
    expect((await bodyStyle(page)).opacity).toBe("0");

    await ctx.close();
  });

  test("出ている途中で消されても、消える動きに切り替わる", async ({ browser }) => {
    // 出る動きを始まった所で止めておき、その途中で消す
    const { ctx, page } = await openNote(browser, "no-preference", { pauseAppear: true });
    await expect.poll(() => runningAnimations(page)).toEqual(["note-appear"]);

    await sendVanish(page);

    await expect.poll(() => runningAnimations(page)).toEqual(["note-vanish"]);
    await expect.poll(() => bodyStyle(page).then((s) => s.opacity)).toBe("0");

    await ctx.close();
  });

  test("「視差効果を減らす」ではフェードだけで、縮小しない", async ({ browser }) => {
    const { ctx, page } = await openNote(browser, "reduce");
    await expect.poll(() => bodyStyle(page)).toEqual({ opacity: "1", transform: "none", className: "" });

    await sendVanish(page);

    await expect.poll(() => startedAnimations(page)).toEqual([
      { name: "note-appear-fade", duration: 200, scales: false },
      { name: "note-vanish-fade", duration: 150, scales: false },
    ]);
    await expect.poll(() => bodyStyle(page).then((s) => s.opacity)).toBe("0");

    await ctx.close();
  });
});
