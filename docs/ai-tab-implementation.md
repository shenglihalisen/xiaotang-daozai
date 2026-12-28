# 工作台「AI 助手」实现说明（2026-12-26）

> ⚠️ **历史实现说明，已过时。当前代码请看 `src/office/tabs.rs::draw_ai_native`、`src/dsh_sdk.rs` 与仓库根 `HANDOFF.md`。**
>
> 代码：
- `src/office/tabs.rs` → `draw_ai`：工作台第 6 个分栏的 UI（agent 横排、消息气泡、输入块）。
- `src/office/mod.rs` → `Tab::Ai`、`office_input` 里的 `ai_input`（输入框叠加 TextEdit，回车发送）。
- `src/ai.rs` → `State`（input/messages/busy/rx/permission/model_idx/skill_on/attach/workspace）+ `send/poll/new_chat` + `run_agent`。
- `src/app.rs` → `App.ai: crate::ai::State`。

运行：
- 小 agent（0）：OpenAI 兼容 `POST {base_url}/chat/completions`，读 `%APPDATA%\\Daozai\\ai.json`：
  `{"base_url":"https://api.deepseek.com","model":"deepseek-chat","api_key":"…"}`
  也可用环境变量 `DAOZAI_AI_BASE_URL` / `DAOZAI_AI_MODEL` / `DAOZAI_AI_API_KEY`。
- 1 Claude：`%APPDATA%\\npm\\node_modules\\@anthropic-ai\\claude-code\\bin\\claude.exe -p <prompt>`
- 2 Codex：`node ...\\@openai\\codex\\bin\\codex.js exec <prompt>`
- 3 Pi：`pi -p <prompt>`（本机没装，会报找不到命令）
- 4 DSH：`dsh -p <prompt>`（本机 PATH 没有）
- 5 OpenCode：`...\\opencode-ai\\bin\\opencode.exe run <prompt>`
- 子进程都带 CREATE_NO_WINDOW；后台线程跑，UI 每帧 `poll()` 收结果。
- 可选：`/api` 的 key 等只读本地文件，不进日志。
