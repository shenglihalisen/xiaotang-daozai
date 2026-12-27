# 岛仔精简 DSH（daozai-slim）preset

> 2026-12-27。bundle 源在 `integrations/daozai-slim-preset/`。设计依据见 [dsh-native-option-analysis.md](./dsh-native-option-analysis.md)。

## 保留的功能

**保留（DSH 原生这一整套仍然在）**
- 原生 session 列表 / 新建 / 继续 / 历史 / 流式回复 / 停止（同一个 `ctx.sessionController`）
- 模型选择（DSH 原生 model selection）
- `time-context`（知道今天/现在时间，才能理解「明天下午3点」）+ `persona`
- `compaction`（较长对话自动压缩）
- 文件：`@deepseek-ai/dsh-tool-fs`（读 / 写 / 改）+ `glob`、`grep`（`dsh-tool-fs-search`）
- **2026-12-27 又补回**：`agent-instructions`（读 AGENTS.md/CLAUDE.md）、`tool-ask-user`（向用户提问）、`present`（文件交付声明）、`tool-document`（Office 文档工具）、`tool-schedule`（schedule_create/list/view/edit）
- 岛仔小工具（`daozai.exe --mcp`，白名单只有 4 个）：
  - `mcp__daozai__add_todo` 新增待办/提醒
  - `mcp__daozai__list_todos` 查待办
  - `mcp__daozai__list_calendar` 查日程
  - `mcp__daozai__focus_timer` 番茄钟

**砍掉（不挂这些插件）**
- ~~bash / pwsh / 终端~~ → **2026-12-27 小蛋糕：保留**
- ~~文件读/写/编辑（`dsh-tool-fs`）~~ → **保留**
- jobs、subagent、skill、plan/goal、worktree
- 网页搜索/抓取

**兜底**
- 小助手做不了 → 它按 persona 回「这个我做不了，请转完整 DSH」→ 岛仔 UI 的「转完整 DSH」新建一个 `standard` preset 的 DSH session，带上原话。

## 白名单

2026-12-27 起取消 allow 白名单：preset 挂的 `dsh-tool-bash/pwsh`、`dsh-tool-fs`、`dsh-tool-fs-search`、`daozai-mcp` 全部工具（`mcp__daozai__add_todo/list_todos/list_calendar/focus_timer`）全开。

## 文件

- `integrations/daozai-slim-preset/package.json` — DSH bundle 清单（`dsh.bundle.patch`）
- `integrations/daozai-slim-preset/cordis.patch.yml` — `@deepseek-ai/dsh-agent-preset` 声明，`config.id = daozai-slim`
