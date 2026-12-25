<div align="center">
  <img src="assets/app-icon.png" alt="貼っとっと" width="128" />
  <h1>🐻 貼っとっと (Hattotto)</h1>
  <p>デスクトップにぺたぺた貼れる、熊の手つき付箋アプリ<br>軽量・ネイティブ・macOS Stickies ライクな操作感</p>
</div>

<p align="center">
  <a href="README.md">English</a>
</p>

<p align="center">
  <img src="assets/hero.ja.svg" alt="貼っとっと スクリーンショット" width="600" />
</p>

## こだわりポイント

macOS Stickies との主な違い

- Markdown が書ける
- 一つの付箋をクリックしたら全付箋が前面に出てくる
  - Alfred などのランチャーや Mission Control から開くときに便利！
- 削除した付箋をゴミ箱から戻せる
- よく使うボタンが付箋の上に表示できる

## 機能

- 📋 Markdown 対応
  - 👀 カーソルが太字やリンクの中にあるときだけ、その部分の Markdown 記法が見える。ほかは描画されたまま
  - ✏️ 入力補助付き（箇条書き・番号リスト等の Enter 自動継続）
  - 🔗 リッチテキストのペーストは Markdown に自動変換
- 🪟 一つの付箋をクリックしたら全付箋が前面に出てくる
- 🎨 6 色のカラーテーマ
- 🗑️ ゴミ箱機能（削除した付箋を復元可能・最大 200 件保持）
- 🔍 付箋ごとのズーム設定（⌘+ / ⌘- / ⌘0）
- 🧲 散らばった付箋を、操作中の付箋の周りに重ならないよう集める（表示メニュー / メニューバー / 右クリック）
- 📌 メニューバーのアイコンから、付箋の新規作成・全付箋を前面に出す・整列・ゴミ箱・設定・ヘルプを使える
- 🌐 日本語・英語の表示切替（OS のロケールに従うか、設定画面で固定）
- ⚙️ 設定画面（デフォルトカラー / 透過度 / 新しい付箋のズーム / 表示ボタン制御 / 削除確認 / メニューバーアイコンの表示 / 自動起動）

## インストール

### Homebrew (推奨)

```bash
brew trust somei-san/tap
brew install --cask somei-san/tap/hattotto
```

`brew trust` は初回のみ必要です。Homebrew 6 以降、信頼していない tap の cask は読み込まれません。これを省くと `brew upgrade` が hattotto をエラーも出さず飛ばすため、更新されないことに気づきにくくなります。

> **Note:** コード署名がないため、インストール時に quarantine 属性を自動解除します。

## コマンドライン

ターミナルや AI エージェントから、付箋を読む・足す・書き換える・捨てることができます。Homebrew で入れると `hattotto` コマンドが使えます。

```bash
hattotto list                         # 付箋の一覧（id・色・最初の行）
hattotto list --json                  # 全文を含む JSON
hattotto show 64d2b347                # 1 枚の本文（id は区別できるところまでで可）
hattotto add "牛乳を買う"              # 付箋を足し、id を出す
hattotto add --color blue - < memo.md # 標準入力から足す
hattotto check 64d2b347 牛乳          # 「牛乳」のチェックボックスにチェックを付ける
hattotto uncheck 64d2b347 --line 3    # 本文の 3 行目のチェックを外す
hattotto edit 64d2b347 "新しい本文"    # 本文をまるごと置き換える（- で標準入力から）
hattotto delete 64d2b347              # ゴミ箱へ移す
```

付箋を変えるコマンドは、アプリが起動していなければ起動します。開いている付箋で入力中でも、別の行への入力は消えません。`edit` や `check` の変更は、その付箋の ⌘Z で戻せます。`delete` は確認せずにゴミ箱へ移すので、間違えたらゴミ箱から戻してください（空の付箋はゴミ箱に残りません）。

### AI エージェントに使ってもらう

エージェントは、コマンドが入っているだけでは `hattotto` に気づきません。次のコマンドでスキル（エージェント向けの説明書）を入れると、「付箋に書いておいて」と頼むだけで使ってくれます。Claude Code や Codex などに対応しています（Node.js が必要です）。

```bash
npx skills add somei-san/hattotto --skill hattotto-sticky-notes -g
```

スキルを使わない場合は、`~/.claude/CLAUDE.md` や `~/.codex/AGENTS.md` に次の 1 行を足してください。

```markdown
デスクトップの付箋は `hattotto` コマンドで読み書きできる。使い方は `hattotto --help` で確認する。
```

## データ保存先

```
~/Library/Application Support/com.hattotto.app/
├── notes.json      # 付箋データ
├── settings.json   # 設定
└── trash.json      # ゴミ箱（最大 200 件）
```

## リンク

- [開発ガイド](DEVELOPMENT.md)
- [Homebrew Tap リポジトリ](https://github.com/somei-san/homebrew-tap)

## 支援

[![Buy Me a Coffee](https://img.shields.io/badge/Buy%20Me%20a%20Coffee-support-FFDD00?logo=buymeacoffee&logoColor=black)](https://buymeacoffee.com/somei)

## 名前の由来

「貼っとっと」とは熊本弁で「貼ってるよ」という意味です
