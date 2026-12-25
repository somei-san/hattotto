// AI エージェント向けのスキル（skills/）と、CLI のヘルプの照合テスト。
// スキルは利用者の手元に配られ、エージェントはそこに書かれたコマンドをそのまま実行する。
// CLI にコマンドを足す・変えるときに、スキルの直し忘れを検出する。
const { test, describe } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");

const root = path.join(__dirname, "..", "..");
const read = (p) => fs.readFileSync(path.join(root, p), "utf8");
const SKILL_NAME = "hattotto-sticky-notes";

/** 行頭が `hattotto <コマンド>` の行からコマンド名を集める */
function commandNames(text) {
  const names = [...text.matchAll(/^\s*hattotto ([a-z]+)/gm)].map((m) => m[1]);
  return [...new Set(names)].sort();
}

function usage() {
  const block = read("src-tauri/src/cli.rs").match(/const USAGE: &str = "([\s\S]*?)";/);
  assert.ok(block, "USAGE が cli.rs に見つからない");
  return block[1];
}

describe("AI エージェント向けのスキル", () => {
  const skill = read(`skills/${SKILL_NAME}/SKILL.md`);

  test("抽出の空振り検知: ヘルプからコマンドが取れている", () => {
    assert.ok(commandNames(usage()).includes("list"));
  });

  test("CLI のコマンドを過不足なく載せている", () => {
    assert.deepEqual(commandNames(skill), commandNames(usage()));
  });

  test("name がフォルダ名と一致する（違うとスキルとして読み込まれないことがある）", () => {
    assert.match(skill, new RegExp(`^---\\nname: ${SKILL_NAME}\\n`));
  });

  test("日英 README の導入コマンドが実在するスキルを指す", () => {
    for (const name of ["README.md", "README.ja.md"]) {
      const names = [...read(name).matchAll(/--skill (\S+)/g)].map((m) => m[1]);
      assert.deepEqual(names, [SKILL_NAME], name);
    }
  });
});
