# 岛仔内嵌 AI · v3：双轨助手（本地 Agent 聚合 + 小助手）\n\n> ⚠️ **历史方案文档，已过时。当前 AI 实现请看仓库根 `HANDOFF.md` 与 `src/dsh_sdk.rs`（用户已否决 WebView2 套壳，走原生 egui + 独立内核）。**
>
> 2026-12-27：自研对话框有长度截断等问题，改走 DSH 原生接入 → 见 [dsh-native-integration-plan.md](./dsh-native-integration-plan.md)（待拍板）

> 2026-12-26。小蛋糕新要求：
> ① 可以选择**工作区文件**；② 可以**自定义 API**；③ 对话**直接在岛上**完成；
> ④ AI 分两种：**本地 Agent**（在岛上新建对话，Claude Code / Codex / DSH）和**小 Agent**（只做建日程、找东西这类小活）。
> 同类开源项目调研见 §7；深读笔记 [agent-projects-research.md](./agent-projects-research.md)（2026-12-26，已据此定稿：ACP/Executor/handoff/final_answer 等）。取代 v2（v2 的「小助手」部分照用，§4）。

## 0. 一句话

岛仔 AI 面板 = 一个**在岛里打开的对话窗口**，顶部有两个车道：

- **本地 Agent 车道（大）**：在岛上新建/继续 **Claude Code、Codex、DSH** 的对话（选工作区目录、可带文件）；本质是给这些本地 CLI 做「聚合 + 前端」。
- **小 Agent 车道（小）**：岛仔自带的 LLM + MCP 小助手，只干「加待办、建日程、找文件、开页面、番茄钟」这类小活。

两者共用：对话框、模型/API 设置、工作区选择、消息记录。

## 1. 界面

```
┌──────────── 岛仔 AI 对话（岛内面板，撑满岛体 432×514）────────────┐
│  顶部： [ 小助手 ] [ Claude ] [ Codex ] [ DSH ]        ＋ 新建    │
│  ────────────────────────────────────────────────────────────── │
│  工作区： D:\workbuddyprojets\daozai  ▾     📎 引用工作区文件    │
│  ────────────────────────────────────────────────────────────── │
│  （消息区：user / assistant 气泡，可滚）                         │
│                                                                  │
│  … Claude: 我把 watch/src/common/config.js 改好了 …             │
│  ────────────────────────────────────────────────────────────── │
│  输入框 ………………………………  ⏎ 发送   ■ 停止                       │
└──────────────────────────────────────────────────────────────────┘
```

- 入口：热键（Ctrl+Shift+A）+ 设置页「AI 助手 → 打开」。仍是覆盖面板，**不加新 page 数组**。
- 顶部 5 个「对话对象」按钮 = 切换会话的 kind，同时下方是「该 kind 的会话列表」（点开继续）。
- **工作区**：一个路径 chip，点开选目录（原生 folder picker）；工作区就是本地 agent 的 cwd，也决定小助手 `find_files` 的根。
- **引用工作区文件**：列出所选工作区的文件（有界，最多 200 条），点选若干 → 以 `@相对路径` 附件加到这条消息前（不是全量读内容）。也可以「把整个目录当上下文」开关（仅小助手用：只给 file 列表，不读内容）。

## 2. 本地 Agent 车道（大）

### 2.1 三种 Adapter

统一接口 `AgentAdapter`（`src/agents/mod.rs`）：

```
list_sessions() -> Vec<AgentSession>
new_session(workspace) -> AgentSession
send(session_id, text, attachments) -> stream chunk
stop(session_id) / delete(session_id)
```

`AgentSession { id, kind: Claude|Codex|Dsh, title, cwd, created_at, updated_at, status: idle|running|error }`

| kind | 怎么起 | 怎么续 |
|---|---|---|
| **Claude Code** | `claude -p "<text>" --output-format stream-json --verbose`，cwd=工作区；拿 `system.init.session_id` | 同一会话 `claude --resume <session_id> -p ...` |
| **Codex** | `codex exec --json "<text>"`，cwd=工作区 | `codex resume <session_id> ...` |
| **DSH** | 走现有 DSH Host：`dsh` 自己的会话 API（我们已有 daozai-harness 插件这条通路：给 DSH 插件加「新建会话/发消息/取会话列表」的 request）| DSH 原生 session 继续 |

- 本机已装：`claude`、`codex`、`opencode`、`gemini` 的 npm CLI 都在（PATH 里）；DSH 用自己宿主 APIs。
- 子进程：`std::process::Command`，**stdout 按行 JSON 读**（stream-json / codex 的 --json），归一化成统一的 chunk：`{type: text|tool|meta|done|error, text}`。
- **会话持久化**：`%APPDATA%\Daozai\ai\sessions.json`（id, kind, cwd, title, createdAt, updatedAt；消息只存最近 200 条 or 只存 pointer）。
- **停止**：向子进程发终止信号（Windows ctrl-c 或 TerminateProcess）；状态 → error/idle。
- 并发：同屏最多同时 1 个 running；切会话保留后台。
- **不要 shell 字符串拼接**：argv 数组直传；text 走 stdin 或参数（避免注入）。
- 工作区路径必须存在且是目录；新建会话时默认上次工作区。

### 2.2 参考：这些 CLI 的常见参数（实现前以本机 --help 为准）

- Claude Code: `-p/--print`（非交互）、`--output-format stream-json`、`--resume <id>`、`--add-dir`、`--permission-mode`。
- Codex: `codex exec "..."`、`--json`、`--cd <dir>`、`codex resume`；配置 `CODEX_HOME`。
- DSH: 当前运行中的 DSH Host 的 session/api，由我们已有 `daozai-harness` DSH 插件扩展（提示词路：`session.new` / `session.list` / `session.input`）。

## 3. 小 Agent 车道（小）

照 v2 的「小助手」：LLM (OpenAI 兼容) + MCP 工具。

- 只做小活：`add_todo`、`list_todos`、`complete_todo`、`list_calendar`、`focus_timer`、`find_files`、`read_text_file`、`open_page`、`media_control`、`set_volume`、`show_notice`、`get_state`
- 权限位照旧（todo_write/calendar_read/focus_control/todo_read/files_read/island_control），默认全关
- 确认（写操作先预览）＋撤销；短记忆（最近 8 轮）
- 快捷命令（无 LLM 兜底）：「今日待办」「开始 25 分钟专注」…
- 绝不给 shell、写文件、删文件

**和本地 Agent 的边界**：超出「小活」的（写代码、改文件、长任务）→ 面板提示「这个要转给本地 Agent」→ 一键用刚说的话新建/继续一个 Claude/Codex/DSH 会话（带当前工作区）。

## 4. 自定义 API（设置）

设置页新增「AI 助手」：

| 项 | 默认 | 说明 |
|---|---|---|
| `ai_provider` | 无 | 下拉：`DeepSeek 官方` / `OpenAI 兼容` / `本机 Ollama` / 自定义 |
| `ai_base_url` | `https://api.deepseek.com` | 任意 OpenAI 兼容根 |
| `ai_model` | `deepseek-chat` | |
| `ai_api_key` | — | **只存 Windows 凭据管理器**（`Daozai.ai`）；不写 settings、不进日志 |
| `ai_extra_headers` | — | 可选（企业网关）|
| `ai_confirm_writes` / `ai_route` / `ai_file_roots` | 见 v2 | |

**多 provider 档位**（参考 cc-switch/claude-code-router）：`providers[]: {name, baseUrl, model, key}` 可存多份、一键切。
**给本地 Agent 自定义 API**：子进程环境变量透传 — Claude Code: `ANTHROPIC_BASE_URL` / `ANTHROPIC_AUTH_TOKEN` / `ANTHROPIC_MODEL`；
Codex: `OPENAI_BASE_URL` / `OPENAI_API_KEY` / `model`。面板里只显示「用 CLI 自己的配置」或「覆盖来自岛仔档案」。
也可以像 claude-code-router 那样起一个本机 OpenAI 兼容网关做统一切路由（P2 之后）。

**安全**：key 只存 Credential Manager；日志打码；测试连接（`/models`）失败给明确原因。

## 5. 工作区文件

- 选目录 = **工作区**（`workspace`）：本地 Agent 的 cwd；小助手 find_files 的根。
- 选文件 = **附件**（`attachments: [相对路径]`）：插入消息前文 `@path`，或不自动读（由 Agent 自己读）。
- 小助手允许的根（`ai_file_roots`）默认 = 桌面/文档/下载；可以用面板 [设置] 增删。
- 不做全盘索引；不给整个盘（除非用户显式选）。
- 界面显示：工作区路径；文件选择列表（有界 200）；搜索框。

## 6. 与现有 `/w/input` 的关系

- 手表键盘 `/w/input` 的 `input_target` 除了 DSH 会话，再加 `daozai-ai`（小助手）；本地 Agent 的会话也能作为 `input_target`（就是它的 `AgentSession.id` 列表）。
- 面板输入与手表输入共用同一条 `input` 队列；`input_sessions` 上报列表包含：小助手 + DSH + Claude/Codex 会话。
- DSH 插件（`~/.dsh/daozai-harness-adapter`）的 `input_sessions` 仍照旧上报；本地 Agent adapter 的会话在岛仔内部加进同一个列表。

## 7. 同类开源项目调研（2026-12-26）

### 7.1 多 Agent 聚合 / 本地 agent 工作台

| 项目 | 星 | 是什么 | 可借鉴 |
|---|---:|---|---|
| [spacering-net/codeg](https://github.com/spacering-net/codeg) | ★5.1k | 「Collaborative multi-agent AI coding workspace: aggregate sessions from Claude Code, Codex, OpenCode, Pi, Grok, Antigravity…」桌面 app / 自托管 / Docker | 会话聚合、多 agent 并列表 |
| [BloopAI/vibe-kanban](https://github.com/BloopAI/vibe-kanban) | ★29k | 看板管理 Claude Code / Codex / 任意 coding agent | 任务卡 + 状态机 + 多 agent 并行 |
| [musistudio/claude-code-router](https://github.com/musistudio/claude-code-router) | ★38.7k | 本地控制面：为所有 agent 路由模型/能力/工具 | 本地路由、模型换源 |
| [farion1231/cc-switch](https://github.com/farion1231/cc-switch) | ★164k | 跨平台桌面 All-in-One：统一管理 Claude Code / Codex / OpenCode / DSH 的配置、供应商切换 | 「自定义 API」多档位切换的 UX |
| [asheshgoplani/agent-deck](https://github.com/asheshgoplani/agent-deck) | ★1.5k | 终端会话管理器：一个 TUI 管 Claude、Gemini、OpenCode、Codex… | 会话列表/状态/切换 |
| [Kettu（GitHubDaily 推荐）](https://github.com/GitHubDaily/GitHubDaily/issues/1611) | — | 「把 Claude Code、Codex 等 48 款 AI 编程 Agent 放进同一个工作台」 | 48 家的启动适配（大量 CLI 参数） |

### 7.2 小 Agent / 轻量 Agent 框架（可调的小活）

- [smolagents](https://smolagents.org/)（HuggingFace）：最轻量，几行起一个带 tools 的 agent（`CodeAgent` 直接写代码调工具）。
- [openai/openai-agents-js](https://github.com/openai/openai-agents-js)（也有 python 版）：轻量多 agent 工作流，tools/handoff。
- [Pydantic AI](https://ai.pydantic.dev/)：类型安全的 agent + tool 调用（Python）。
- LangGraph / CrewAI / AutoGen：重型多 agent 编排（我们是 Rust + 单助手，不引）。
- 取它们的共同点：**工具声明（JSON Schema）+ 循环 tool_calls + max_steps** — 我们 v2 已经这么设计。

### 7.3 LLM API 聚合网关

- [LiteLLM](https://litellm.vercel.app/)：100+ 模型统一 OpenAI 兼容端点、路由/回退。
- [one-api](https://github.com/songquanpeng/one-api) / **new-api**：国内常用 LLM API 聚合（多 key 分发、额度）。
- 我们的「自定义 API」= 一个 OpenAI 兼容地址 + key，和这些兼容；可选本地网关 `http://127.0.0.1:3425/v1`（本机 Magpie）。

### 7.4 结论（抄什么，不抄什么）

- 抄 **codeg / vibe-kanban** 的「会话聚合列表 + 状态」的 UI 模型：顶部分 kind 的 session 列表、running/idle。
- 抄 **claude-code-router / cc-switch** 的「多 provider 档案 + 一键切」设置 UX；本地 agent 的 API 也走它那套环境变量透传。
- 抄 **agent-deck** 的「一个窗口管多 CLI」；但我们不抄终端 TUI（我们是岛内对话气泡）。
- 小 agent 只抄 **smolagents / OpenAI Agents SDK** 的「工具调用循环」思想（v2 已写）。
- 不引入 LangGraph/CrewAI 这种重框架；Rust 小实现即可。

## 8. 模块（在 v2 基础上加）

```
src/agents/mod.rs      AgentAdapter trait / AgentSession 类型 / 会话 registry
src/agents/claude.rs   Claude Code adapter（-p --output-format stream-json）
src/agents/codex.rs    Codex adapter（codex exec --json）
src/agents/dsh.rs      DSH adapter（通过现有 daozai-harness DSH 插件扩展）
src/ai/panel.rs        对话面板（消息列表/输入框/顶部 kind tab/工作区 chip）
src/ai/workspace.rs    目录选择 + 文件枚举（有界）+ @path 附件
src/ai/providers.rs    provider 档位 + Credential Manager key
src/ai/mod.rs,llm.rs,tools.rs,mcp_client.rs,ui.rs   （v2）
```

## 9. 里程碑（v3 顺序）

| 阶段 | 内容 |
|---|---|
| P0 | 小助手 MVP（v2 的 P0-P3）：LLM 兼容 client + MCP 工具 + 面板 + 确认/快捷命令 |
| P1 | 面板加「本地 Agent」tab + Claude Code adapter（新建会话/工作区/流式输出/停止）|
| P2 | Codex adapter + DSH adapter（会话列表/新建/发送）|
| P3 | 工作区文件选择 + @附件；自定义 API 多档位；input_target 接 daozai-ai + agent 会话 |
| P4 | 打磨：会话持久化/标题、错误、日志、真机验收 |

## 10. 待拍板

1. 本地 Agent 先做哪个：Claude Code → Codex → DSH（按这个顺序？）
2. 「新建对话」是否允许选任意工作区目录（还是只能选已打开的）？
3. 自定义 API：只给「小助手」用，还是也给 Claude/Codex 子进程透传（覆盖它们的 env）？
4. 面板入口热键 Ctrl+Shift+A 行？
5. 小助手写操作默认「先确认」？
