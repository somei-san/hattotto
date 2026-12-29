import js from "@eslint/js";
import globals from "globals";

// src/ の各 script が定義するトップレベル識別子。classic script なので、
// 先に読み込まれたファイルの識別子が後続のファイルからそのまま見える。
// 下の files ブロックは各 HTML の <script> の並びと一致させること。
// ずれていると no-undef が実行時の ReferenceError を見逃す。
const utils = { escapeHtml: "readonly", showToast: "readonly" };
const i18n = { I18N: "readonly" };
const markdown = {
  inlineMarkdown: "readonly",
  renderMarkdown: "readonly",
  inlineSegments: "readonly",
  parseImageAlt: "readonly",
  scanFenceRanges: "readonly",
  isRevealableKind: "readonly",
  classifyLine: "readonly",
  lineConversionOccurred: "readonly",
  inlineKindCounts: "readonly",
  CODE_RE: "readonly",
  BOLD_ITALIC_RE: "readonly",
  BOLD_RE: "readonly",
  ITALIC_RE: "readonly",
  DEL_RE: "readonly",
};
const noteLines = {
  blockOffset: "readonly",
  markerLength: "readonly",
  LIST_PATTERNS: "readonly",
  stripIndent: "readonly",
  getAutoPrefix: "readonly",
  isEmptyListItem: "readonly",
  CHECKBOX_RE: "readonly",
  isImageOnlyLine: "readonly",
  isCheckboxLine: "readonly",
  visibleOffsetToRawOffset: "readonly",
  visibleOffsetFromRawOffset: "readonly",
  revealTargetAt: "readonly",
  scanCodeSpans: "readonly",
  rangeTouchesCodeSpan: "readonly",
  deletionSurvivingFragment: "readonly",
  widenRangeForEmptiedDecorations: "readonly",
  resolveMarkerRun: "readonly",
  toggleEmphasisMarkers: "readonly",
  cycleMarkerRun: "readonly",
  INLINE_FORMATS: "readonly",
  lineFormatOf: "readonly",
  setLineFormat: "readonly",
  inlineFormatsAt: "readonly",
  setInlineFormat: "readonly",
  isValidImageRelPath: "readonly",
  rewriteImageWidth: "readonly",
  stripFileExtension: "readonly",
  formatDateForAlt: "readonly",
  isGenericImageFileName: "readonly",
  decideImageAlt: "readonly",
  sanitizeAltText: "readonly",
  sanitizeImageAlt: "readonly",
  sanitizeUrl: "readonly",
  isDataUri: "readonly",
  MAX_IMAGE_BYTES: "readonly",
  DATA_URI_TOO_LARGE: "readonly",
  decodeDataUri: "readonly",
  graphemesOf: "readonly",
};
const history = {
  createHistory: "readonly",
  firstDiffLine: "readonly",
  diffColumn: "readonly",
};
const merge = { mergeContent: "readonly", mapPosition: "readonly" };

export default [
  { ignores: ["playwright-report/", "test-results/", "src-tauri/target/"] },

  js.configs.recommended,

  {
    files: ["src/**/*.js"],
    languageOptions: { sourceType: "script", globals: globals.browser },
  },

  // module は tests/unit から require するためのガード（typeof module）で参照する
  // utils.js は最初に読まれるので追加の globals は module のみ
  { files: ["src/utils.js"], languageOptions: { globals: { module: "readonly" } } },
  { files: ["src/i18n.js"], languageOptions: { globals: { ...utils, module: "readonly" } } },
  { files: ["src/markdown.js"], languageOptions: { globals: { ...utils, ...i18n, module: "readonly" } } },
  {
    files: ["src/note-lines.js"],
    languageOptions: { globals: { ...utils, ...i18n, ...markdown, module: "readonly" } },
  },
  {
    files: ["src/history.js"],
    languageOptions: {
      globals: { ...utils, ...i18n, ...markdown, ...noteLines, module: "readonly" },
    },
  },
  {
    files: ["src/merge.js"],
    languageOptions: {
      globals: { ...utils, ...i18n, ...markdown, ...noteLines, ...history, module: "readonly" },
    },
  },
  {
    files: ["src/note.js"],
    languageOptions: {
      globals: { ...utils, ...i18n, ...markdown, ...noteLines, ...history, ...merge },
    },
  },
  {
    files: ["src/settings.js", "src/trash.js"],
    languageOptions: { globals: { ...utils, ...i18n } },
  },

  {
    files: ["tests/unit/**/*.js"],
    languageOptions: { sourceType: "commonjs", globals: globals.node },
  },
];
