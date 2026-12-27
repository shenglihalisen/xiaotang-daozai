# 岛仔精简 DSH（daozai-slim）preset

> 2026-12-27。bundle 源在 `integrations/daozai-slim-preset/`。设计依据见 [dsh-native-option-analysis.md](./dsh-native-option-analysis.md)。

## 保留的功能

**保留（DSH 原生这一整套仍然在）**
- 原生 session 列表 / 新建 / 继续 / 历史 / 流式回复 / 停止（同一个 `ctx.sessionController`）
- 模型选择（DSH 原生 model selection）
- `time-context`（知道今天/现在时间，才能理解「明天下午3点」）+ `persona`
- `compaction`（较长对话自动压缩）
- 只读文件搜索：`glob`、`grep`（`dsh-tool-fs-search`，不动文件）
- 岛仔小工具（`daozai.exe --mcp`，白名单只有 4 个）：
  - `mcp__daozai__add_todo` 新增待办/提醒
  - `mcp__daozai__list_todos` 查待办
  - `mcp__daozai__list_calendar` 查日程
  - `mcp__daozai__focus_timer` 番茄钟

**砍掉（不挂这些插件）**
- bash / pwsh / 终端
- 文件读/写/编辑（`dsh-tool-fs`）
- jobs、subagent、skill、plan/goal、worktree
- 网页搜索/抓取

**兜底**
- 小助手做不了 → 它按 persona 回「这个我做不了，请转完整 DSH」→ 岛仔 UI 的「转完整 DSH」新建一个 `standard` preset 的 DSH session，带上原话。

## 白名单（`tool-registry-native.config.allow`）

`mcp__daozai__add_todo`, `mcp__daozai__list_todos`, `mcp__daozai__list_calendar`, `mcp__daozai__focus_timer`, `glob`, `grep`

## 文件

- `integrations/daozai-slim-preset/package.json` — DSH bundle 清单（`dsh.bundle.patch`）
- `integrations/daozai-slim-preset/cordis.patch.yml` — `@deepseek-ai/dsh-agent-preset` 声明，`config.id = daozai-slim`
