# 多 Agent 聚合 / 小 Agent 框架 · 研究笔记（v3 落地依据）

> 2026-12-26。只研究「多 agent 聚合」和「小 agent 框架」两类（「API 聚合」小蛋糕说用不上，已删）。
> 方法：拉 README + GitHub repo tree + 关键源码文件（codeg 的 `codeg-acp`、vibe-kanban 的 `crates/executors`、smolagents 的 `agents.py`/`tools.py`、openai-agents-python 的 README）。

## 1. 一句话结论

**多 agent 聚合项目的共同底座是「统一协议 + 会话模型」**——主流都在往 **ACP（Agent Client Protocol）** 上靠：codeg 有整包 `codeg-acp`（`agent_client_protocol` crate），vibe-kanban 有 `crates/executors/src/executors/acp/` 一整套。
**小 agent 框架的共同底座是「极小的 tool-call 循环」**——smolagents 的 loop ~1000 行、显式 `final_answer` 终止、`max_steps`/`step_callbacks`/token usage 都该抄；OpenAI Agents SDK 的 **handoff / agents-as-tools / guardrails / sessions / tracing** 值得抄成我们的接口。

## 2. 多 Agent 聚合

### 2.1 spacering-net/codeg（★5.1k，Rust/Tauri）

- 定位：多 agent 编程工作台，**20 个内置 agent + 任意 ACP agent**，统一成结构化 chat（tool cards / diff / 交互回复）。
- 源码结构：`src-tauri/crates/codeg-acp/src/acp/{agent_process,agent_session,session_info,session_state,session_title,chat_bridge,provider_binding,host_tools_policy,...}.rs`
  → 用官方 `agent_client_protocol` crate：主程序自己做 **`session/new`、`session/load`、`session/resume`、`session/prompt`**；
  `agent_session.rs` 里的注释：动态 handler **按 sessionId 把 `session/update` 路由到该会话的 unbounded channel**（因为官方 runtime 只给自己开的 session 路由）→ 这就是「多会话流式」的做法。
- 「Sessions that travel」：可从磁盘导入/search/resume 各 agent 的历史；标签；`@` 某 agent 来 delegate；`@` 分享会话。多 agent 协作：并排跑，进度流进同一会话。
- 还有：worktree 里 unattended to-dos、token usage、MCP 扫描/registry、URL scheme `codeg://session/<id>`。
- **抄**：ACP 协议做 adapter 边界；sessionId 路由 session/update；`@agent` 语法的 delegation；session 列表带 cwd/标题/时间。

### 2.2 BloopAI/vibe-kanban（★29k，Rust）

- 源码 `crates/executors/src/executors/{mod,claude,codex,copilot,cursor,droid,gemini,opencode,qwen,...}.rs`：
  一个大 `enum Executor`（`enum_dispatch`）+ 每个 agent 一个 struct，同一 trait。共同对象：
  `ExecutorAction`（`coding_agent_initial` / `coding_agent_follow_up` / `review`）、`ExecutorProfile`、`ExecutorApprovalService`、`McpConfig`、`ExecutionEnv`、`MsgStore` 日志归一化。
- DB 模型：`sessions`（含 agent_working_dir、name）、`execution_processes`、`coding_agent_turns`；`crates/worktree-manager` 做 worktree；`crates/mcp` 有 task server tools。
- **抄**：`Executor` trait 的形态（每 CLI 一个 struct）；**initial / follow_up 两种 action 要分开**；profile 概念；approval service；统一日志归一化 `normalize_logs`。
- 不抄：它的看板/工单系统对我们太重。

### 2.3 musistudio/claude-code-router（★38.7k，TS）——只借「provider 档位」的点

- 本地控制面：「route across models, fuse new capabilities, orchestrate tools」。
- 它的价值在「**多 provider 配置档案 + 路由规则 + transformer**」。我们不做网关（小蛋糕说 API 聚合用不上），**只借**「设置里存多份 provider（name/baseUrl/model/key），一键切换、给 CLI 通过环境变量透传」这个 UX。

### 2.4 farion1231/cc-switch（★164k，Rust）

- 跨平台桌面「All-in-One」：统一管理 Claude Code / Codex / OpenCode / DeepSeek Harness 的**供应商配置切换**（ccswitch.io）。
- **抄**：provider 档位切换的界面与「写到各 CLI 自己的配置文件」的做法。我们的「自定义 API」就照这个：全局 provider 档 + 每个 CLI 可选「用自己的配置 / 用岛仔档」。

### 2.5 asheshgoplani/agent-deck（★1.5k，Go）

- Terminal session manager：「One TUI for Claude, Gemini, OpenCode, Codex, and more」。
- **抄**：会话列表的字段（name、cwd、status、最后活动）和键盘切换；不抄 TUI，我们是岛内气泡。

### 2.6 Kettu（GitHubDaily 推荐）

「把 Claude Code、Codex 等 48 款 AI 编程 Agent 放进同一个工作台」——说明**适配表可以很长**：用「可配置的 agent registry（dist JSON/命令模板）」不要每加一个 agent 改一次代码。

### 2.7 另外可借鉴的小点

- **对话条目归一化**：把不同 agent 的流式事件（文本 delta / tool call / tool result / plan / thought）归到同一 `ChatItem` union，前端的 tool card 才画得出来（codeg 的 `chat_bridge`、vibe 的 `normalize_logs`）。
- **会话可迁移**：一个会话有 native_id + kind；resume 用 native id。存 `sessions.json`（我们 v3 已有）。
- **worktree 隔离**：给「后台任务」用。我们这版先不抄，记着。

## 3. 小 Agent 框架

### 3.1 huggingface/smolagents（★? ~2万，Apache-2.0）

读 `src/smolagents/agents.py`（80 KB）与 `tools.py`：

- 自称「the logic for agents fits in ~1,000 lines」——**核心循环要小**。
- 类：`MultiStepAgent`（ReAct 抽象）→ `ToolCallingAgent`（JSON tool call）/ `CodeAgent`（写 Python 代码）。
- 关键参数：`max_steps: int = 20`、`planning_interval`、`step_callbacks`、`final_answer_checks`。
- 每一步产出 `ActionOutput{is_final_answer}` / `ToolOutput{is_final_answer}`；`RunResult{state: "success" | "max_steps_error", steps, token_usage, timing, messages}`。
- 工具：`class Tool(BaseTool)`：`name` / `description` / `inputs`（schema）/ `output_type` / `to_dict()`；`ToolCollection.from_mcp(server_parameters=...)` **把 MCP 服务器上的工具直接变成一个工具集合**。
- `ManagedAgent`：**把一个 agent 包装成一个 tool** 交给另一个 agent 调（多 agent 的简单办法）。
- 还有：`stream_outputs`、step callbacks、`additional_authorized_imports` 沙箱、共享到 Hub。

**抄**：
1. `final_answer` 是一个显式工具 → 循环靠它结束（我们 tool loop: 模型只许调 final_answer 才能结束）。
2. `max_steps` + `RunResult.state = success|max_steps_error` 的语义。
3. **`step_callbacks`** → 我们 UI 每步刷新「正在调 xxx」。
4. `Tool.to_dict()` 的 schema → 直接变成 OpenAI `tools` 格式（我们已有生成器）。
5. `ToolCollection.from_mcp` → 我们已有的「从 daozai --mcp tools/list 取工具」就是它。
6. `ManagedAgent`（agent as tool）→ 小助手把「转给本地 Agent」封装成 `delegate_to_agent` 工具（handoff）。

### 3.2 openai/openai-agents-python（★31.6k，MIT）

README 的 Core concepts（照抄下来）：
- **Agents**：instructions + tools + guardrails + handoffs
- **Tools**：function tools / MCP / hosted tools
- **Agents as tools / Handoffs**：delegating to other agents
- **Guardrails**：input/output validation
- **Human in the loop**：built-in
- **Sessions**：automatic conversation history
- **Tracing**：tracking agent runs

我们抄：
- **handoff 作为第一类返回**：小助手判断「这是大活」时，返回 `{type:"handoff", to:"claude", text:"…"}` → 面板切换成新建 Claude 会话。
- **guardrails**：输入长度/空；输出断言（没调过工具就不许说「已完成」）；每轮 token 预算。
- **sessions**：`previous_response_id` 是它 CDN 的；我们用自己的 `ai_sessions.json`（messages 数组）。
- **tracing**：每个 step 记 `{kind, name, args, result, ms}` → 面板折叠小字。
- **human in the loop**：我们的「写操作先确认」就是它。

### 3.3 pydantic/pydantic-ai（★22k）

类型安全 agent / deps injection / typed outputs。**抄**：tool 的入参校验「先按 schema 校验再用」（我们已有 serde `deny_unknown_fields`）；把依赖（settings、窗口）显式注入而不是全局。可不用。

### 3.4 LangGraph / CrewAI / AutoGen

重型编排框架（图/角色/团队），我们不引。只记一句：它们强调 **state machine / graph**——我们 loop 简单，不必。

## 4. 据此对 v3 的修改（开工前定稿）

1. **Agent adapter 首选 ACP（Agent Client Protocol）**：
   - 新增 `src/agents/acp.rs`：一个 ACP client（JSON-RPC over stdio）：`initialize` → `session/new` → `session/prompt` → 收 `session/update` 通知 → `session/load`/`session/resume`。
   - ACP 的优点：`session/update` 的事件类型统一（text delta、tool call、plan…），不用给每个 CLI 写流解析。
   - 非 ACP 的 CLI（先按本机 `--help` 确认）才退回：`claude -p --output-format stream-json` / `codex exec --json`。
   - 结构照 codeg：`agents/{acp,claude,codex,dsh}.rs` + `AgentAdapter`。
2. **Executor 形态照 vibe-kanban**：`AgentAction::Initial | FollowUp`；每个 kind 的 struct 实现 trait；`AgentProfile`（provider 档位）；日志归一化成 `ChatItem`。
3. **`@agent` 语法照 codeg**：输入框开头 `@claude` `@codex` `@dsh` `@ai` → 直接切到对应车道/会话。
4. **工具循环照 smolagents**：`max_steps: 6`、`final_answer` 显式工具、`step_callbacks`（UI）、`RunResult.state = success|max_steps_error`、`token_usage`/`timing`。
5. **handoff 照 OpenAI Agents SDK**：小助手可返回 handoff → 一键转 Claude/Codex/DSH 新会话（不是普通文本）。
6. **guardrails / tracing 照 OpenAI Agents SDK**：写操作确认；「未调用工具不许说已完成」输出断言；每 step 的 trace 记录。
7. **sessions**：沿用 v3 `sessions.json`；另记 `last trace`。
8. **不抄**：worktree 隔离（后续）、Kanban、自建 API 网关。

## 5. 立刻按这个干（第 1 步）

- 先补 **MCP 小助手工具**（v2 §3 的表）：`list_todos` + `todo_read` 权限位（本步）→ 后面 `get_state`/`complete_todo`/`find_files`/`open_page` 等。
- 然后：`ai::llm` + `ai::runner`（照 smolagents 的 RunResult 形态）+ `ai::panel`（岛内）
- 再：`agents/acp.rs` + Claude adapter → Codex → DSH
