# 岛仔 AI 对话框 · DSH 原生接入技术方案 v1

> ⚠️ **历史方案文档，已过时。当前 AI 实现请看仓库根 `HANDOFF.md` 与 `src/dsh_sdk.rs`。** 本文「待拍板」均为当时状态。
>
> 2026-12-27。状态：**待拍板，尚未动代码**。
> 背景：现在的自研 AI 对话框有硬伤——消息气泡 `one_line(text, 52)` 强制截成一行（长度溢出/看不全），没有真正的流式、工具调用、会话持久化；附件/技能/权限/目标/计划都只是占位状态。小蛋糕提议：**「把 DSH 原生接进去」**。

## 1. 结论先行

**不再自研 LLM 循环、会话存储、CLI 适配器。** 让岛仔的「AI 助手」分栏变成 **DSH 的第二个前端（thin client）**：
会话列表、新建、发消息、流式、历史、工具调用、审批/提问、模型选择，全部用 DSH Host 原生的 `ctx.sessionController` / `ctx.agents` / `ctx.on('session/event')`。

接入通道用 **现有的 `@daozai/deepseek-harness` DSH Host 插件 + plugin-notice 本地 channel**（已经双向通着），不走 DSH Web 的 401 HTTP API，也不 spawn `dsh` CLI。

## 2. 调研到的事实（本机 DSH 0.3.0-rc.5）

来源：`$DSH_INSTALL_DIR` 的 `package.json`、`docs/user/session-control.zh.md`、`@deepseek-ai/dsh-api-session-controller/README.zh.md`，以及 `cordis_inspect` 的 `host Service` 目录。

### 2.1 `ctx.sessionController`（Host Service，生成的 Client Remote 叫 `session`）

| 方法 | 签名（要点） | 用途 |
|---|---|---|
| `list` | `@Remote('list') list(_request: SessionListRequest, signal) -> {items: SessionSummary[]}` | **会话列表**（不恢复冷会话）：`sessionId / updatedAt / running / blank / cwd / agentAvailable / parentSessionId / origin / projections?` |
| `create` | `@Remote('create') create(SessionCreateRequest) -> {sessionId, agentPreset?}` | **新建对话**；请求可带 `workspaceId / cwd / sessionId / agentPreset` |
| `prompt` | `@Remote('prompt') prompt({requestId, sessionId, mode:'queue'|'steer', content: PromptContentPart[], clientTimeZone?}, signal) -> {accepted:true}` | **发消息**（会先 resume 冷 Session）；`content` 是 `{type:'text', text}` block 数组；`requestId` 幂等 |
| `cancel` | `@Remote('cancel') cancel({sessionId}) -> {accepted:true}` | 停止当前 turn |
| `state` | `@Remote state({sessionId}) -> SessionState{cursor, active, running, queue, pendingInput[]}` | 状态点/停按钮/排队 |
| `events` | `@Remote events(SessionPageRequest, signal) -> SessionEventsPage{records, hasMore, cursor}` | 冷读历史分页 |
| `follow` | `@Remote({mode:'stream'}) follow(SessionFollowRequest, signal): AsyncIterable<SessionFollowFrame>` | **一次拿 opening snapshot 之后 gap-free 的持久事件帧 + assistant-stream 流式帧**（推荐主通道） |
| `observeEvent` | `@Remote({mode:'stream'}) observeEvent({address}, signal): AsyncIterable<{type:'ready'}|{type:'event',event}>` | 只订阅事件（无快照） |
| `wait` | `@Remote wait({sessionId, timeoutMs?, afterSeq?, maxMessages?}) -> {reason:'idle'|'input-required'|'timeout', state, output}` | 等静默/等输入 |
| `selectModel` | `@Remote('selectModel') selectModel({sessionId, ...ModelSelection}) -> {selected}` | 选模型 |
| `updateQueue` / `rename` / `fork` / `attachment` | 见 README | 队列、改名、分叉、图片读回 |

`SessionAddress = {kind:'session', sessionId} | {kind:'subagent', parentSessionId, childSessionId, mode}`；事件是 `SessionWireEvent{type, seq, time, data}`（`turn/start`、`step/*`、`user/message`、`assistant/message`、`assistant/attempt`、`tool/call`、`tool/result`、`turn/end`…），`assistant/message.stream` 有 `text-chunks`/`reasoning-chunks`/`tool-call-chunks` 紧凑流。

### 2.2 `ctx.agents`（现有插件已在用）

- `ctx.agents.list(): Agent[]` → `agent.session.id / session.header.cwd / origin / ...`
- `agent.followup({ content:[{type:'text',text}], source:{kind:'user'} })` —— 现有插件给手表键盘文字用的就是它（`index.mjs` `inputTick`：`poll_input_commit` → `agent.followup` → `input_ack`）。
- `ctx.agents.get(id)`、`ctx.agents.create(options)`、`ctx.agents.resume(options)` 等也有。
- 其它：`ctx.sessionTitle` 给会话标题；`ctx.userQuestions` 已经接；`ctx.on('session/event', (session,event)=>…)` 已有监听（现有 `status_update`/`complete` 卡片靠它）。

### 2.3 现有通道（可直接复用，不用新开端口）

- 插件 `~/.dsh/daozai-harness-adapter`（仓库源：`integrations/deepseek-harness/index.mjs`），`inject=['agents','userQuestions']`。
- 它每隔 400ms `query({method:'poll_input_commit'})` 到岛仔的 plugin-notice 服务（`%APPDATA%\Daozai\plugin-notices\daozai.deepseek-harness.json` → `127.0.0.1:<port>` + token）；岛仔通过 `input_sessions` 回传会话列表。**双向已有。**
- 注意：改插件文件后 **DSH Host 必须重载/重启**才生效。

### 2.4 为什么不用 DSH Web 的 HTTP（127.0.0.1:3171）

实测 `/`、`/api`、`/api/session/list` 都是 **401**（Web token）；那是 Client 的 `ctx.remote.session` 通道。照抄要处理 token 和登录态，且跨进程复杂。**插件就在 DSH Host 进程里直接拿 Service，不经 HTTP。**

## 3. 改造方案

### 3.1 架构

```
┌ 岛仔 Workbench「AI 助手」分栏（Rust/egui） ─────────────────┐
│  ai_native::State: sessions[], selected, transcript[], cursor │
│  输入框 → 提交队列 → plugin-notice 本地 HTTP（已有）          │
└───────────────▲──────────────────────────────────────────────┘
                │ query()/poll（现有 400ms tick 扩一个 dsh_tick）
┌───────────────┴ @daozai/deepseek-harness (DSH Host 插件) ────┐
│  ctx.sessionController list/prompt/cancel/create/selectModel     │
│  ctx.agents.list() / ctx.on('session/event')                    │
│  ctx.sessionTitle · ctx.userQuestions · approval/request        │
└──────────────────────────────────────────────────────────────┘
```

### 3.2 新增 bridge 协议（都走现有 query JSON，字段 snake_case，≤128KiB/帧）

**插件 → 岛仔（每 400ms 的 tick 里顺带）：**

| method | payload | 说明 |
|---|---|---|
| `dsh_sessions` | `{sessions:[{id,title,cwd,running,updatedAt,blank,preset?}]}` | 用 `sessionController.list({},signal)` 取；只在有变化时发（≤20 条） |
| `dsh_event` | `{sessionId, seq, kind:'turn_start'|'text'|'reasoning'|'tool_call'|'tool_result'|'turn_end', text?, name?, callId?, error?}` | `ctx.on('session/event')` 收到的统一投影，**只发给当前选中的、或带上 sessionId**；按 seq 去重 |
| `dsh_state` | `{sessionId, cursor, active, running, queue, pendingInput[]}` | `sessionController.state` 的结果（或从事件维护） |

**岛仔 → 插件（岛仔存 pending，插件 `query({method:'poll_dsh_command'})` 取）：**

| 命令 | 参数 | 插件动作 |
|---|---|---|
| `create` | `{cwd?, agentPreset?}` | `ctx.sessionController.create(...)` → 回 `dsh_command_result{id,ok,sessionId}` |
| `prompt` | `{sessionId,text,requestId,mode:'queue'|'steer'}` | `ctx.sessionController.prompt({requestId,sessionId,mode,content:[{type:'text',text}],clientTimeZone})` → accepted |
| `cancel` | `{sessionId}` | `ctx.sessionController.cancel({sessionId})` |
| `select_model` | `{sessionId, selection}` | `ctx.sessionController.selectModel(...)` |
| `refresh` | `{}` | 立刻 `list` 一遍发 `dsh_sessions` |

结果统一 `dsh_command_result{id, ok, error?}`（参照现有 `input_ack{id,sent,error}` 的写法）。命令按顺序、一次一条；超时/断线不重发（`requestId` 幂等可重试）。

### 3.3 建议的显示数据流（用 DSH 的 `follow` 而不是自己拼）

1. 选中会话 → 调 `sessionController.follow({address:{kind:'session',sessionId}, maxMessages:50, turnWindow:{minMessages:50,minTurns:2}, assistantStream:true})`（由插件转成事件流给岛仔；插件可批量 `dsh_event`）。
2. 首包 `type:'snapshot'`：`records` 就是完整历史，`assistantStream` 是正在生的 attempt baseline。
3. 之后 `type:'event'`（持久）、`type:'assistant-stream'`（`start/chunk/end` 流式）逐帧 append；**按 `seq` 缺口检查**：若 `event.seq != cursor+1`，调用 `sessionController.events` 重拉缺口页或整页刷新（不能自己猜补）。
4. 一份 transcript 的渲染：`user/message`→ 右侧气泡；`assistant/message` 的 `content` blocks（`text`/`reasoning`/`tool-call`）→ 全量多行、不做 52 字截断；`tool/call`+`tool/result` → 可折叠工具卡；`turn/end.reason` → 状态点。
5. **弃用现有 `one_line(…,52)` 的截断**；行数/高度自己算，超出可滚动。

### 3.4 UI 改动（工作台 AI 分栏）

| 现状（自研） | 改成（DSH 原生） |
|---|---|
| 上方 6 个 agent 胶囊（小agent/Claude/Codex/Pi/DSH/OpenCode） | 换 **DSH 会话列表**（最近 N 个：标题/项目/更新时间/●运行中）+「＋ 新对话」；可选 `agentPresets` 的 preset 选择（新会话用） |
| 自己 state.messages 气泡 | 来自 `follow`（snapshot+events）的 `SessionWireEvent` → 统一渲染；长文不截断 |
| 自己的输入 → `ai.send` 线程 / CLI / API | → `dsh_command prompt`；`requestId = randomUUID`；有 `queue|steer` 两种 |
| 静态「正在想/调用中」 | `SessionState.running / queue / pendingInput` + assistant-stream 逐字 |
| 停：无 | `cancel` 按钮（`cancel` 只取消当前 turn，保留 queue） |
| 模型 ▼：自己 3 个常量 | `sessionController.selectModel`（候选从 DSH 的模型目录）+ `agentDefaultModel` |
| 技能/权限/目标/计划 占位 | DSH 原生：技能=DSH skills 列表、权限=现有 `approval/request` 审批卡（已有）、计划模式 = DSH 的 agent preset / 工具集（不做 UI 假状态） |

### 3.5 文件改动清单（建议）

**DSH 插件（`integrations/deepseek-harness/index.mjs` → 同步 `~/.dsh/daozai-harness-adapter/index.mjs`）**
- 加 `dsh_tick()`（与 `inputTick` 同一个 setInterval，隔 400ms）：`poll_dsh_command` → 执行 → `dsh_command_result`；`dsh_sessions` 每 N tick；
- 加 `ctx.on('session/event')` 的轻量投影 → `dsh_event`（复用现有监听里的 event.type/data，别发大 `tool/result` 全文，截 2KB/条）；
- `inject` 已有 `agents,userQuestions`，可选 `ctx.get('sessionController')` 用 optional 方式（API 0.3.0-rc.5 不稳定，找不到就报一个 banner：DSH 需 0.3+）。

**岛仔 Rust**
- 新增 `src/ai_native.rs`：`NativeState { sessions, selected, transcript, cursor, running, queue }` + `apply_sessions/apply_event/apply_state` 纯函数（可单测）。
- `src/plugin_notice.rs`：`Action` 加 `DshSessions / DshEvent / DshState / DshCommandResult`；维护 pending `dsh_command` 队列（类似 input commit 队列）。
- `src/office/tabs.rs` `draw_ai` 改读 `ai_native`（去掉旧 `ai.rs` 的 messages）；`src/office/mod.rs` `ai_input` 输入只写 submit 事件。
- 旧的 `src/ai.rs` 的 `small_agent/run_agent/MODEL_NAMES/PERMISSION_NAMES` 先留空壳不再调用，验完删（一次提交）。
- 设置页的 ai.json 不再需要（模型走 DSH 自己的配置）——留只读提示。

## 4. 分步实施（估时）

| 步 | 内容 | 验收 |
|---|---|---|
| **N0** | 插件加 `dsh_sessions` + 岛仔 `ai_native::State` + AI 分栏显示真实 DSH 会话列表 | 打开 AI 分栏能看到当前 DSH 的会话（与 DSH Web 列表一致） |
| **N1** | 选中会话 → follow 拿 snapshot（历史全显，不截断）；事件流 append | 切已有会话能看到完整历史；长回复不溢出 |
| **N2** | `create`／`prompt`／`cancel` → 能新建、能发、能停；运行状态 | 发「你好」→ DSH 回话（逐字）；停按钮有效 |
| **N3** | 模型 selectModel、preset、审批/提问接 island（已有 approval 通道复用） | 切换模型生效；审批/提问在岛内弹 |
| **N4** | 删旧 `ai.rs` 自研 loop/CLI/假状态；回归 | 旧 6 agent 胶囊/假附件/假权限全删；全量测试通过 |

估：N0–N2 约 1.5 天，N3–N4 约 1 天。

## 5. 风险与注意

1. **改插件必须重启 DSH Host**（现有插件也是）。改完 `index.mjs` 要同步 `~/.dsh/daozai-harness-adapter`，然后重启 DSH。
2. DSH 0.3.0-rc.5 的 Remote API 可能有变；所有 `sessionController` 用 `ctx.get(...)` 可选拿，缺了只显示「DSH 需要 0.3+」不崩。**不要**硬注入变成启动失败。
3. **seq 必须单调**：`sessionController.events/follow` 的 `seq` 是序号；丢帧不能瞎补，要按 `events` 页对账或整页刷新。
4. **128KiB frame 上限**：不要把完整 `assistant/message`/`tool/result` 大对象塞 query；只发投影的 text 截断（2KB）、args 1KB，完整内容由 follow/events 的 snapshot 提供。
5. 主 session 只选 `rootSession(session) (origin !== 'subagent')`；subagent 的地址要走 `SessionAddress.kind='subagent'`（本轮可不显示）。
6. 文件/图片附件：DSH `PromptContentPart` 有 image/file block，`ctx.attachments.saveImages/saveFile` 可入，**这轮先不做**（先把文字聊天打通）。
7. 旧的 `ai.json`（deepseek key）可留可删——不再用。

## 6. 待拍板

1. 确认走 **DSH 插件桥**（不是 3171 Web API）？
2. 「agent 横排」改成 DSH **会话列表**还是 DSH **agent preset** 选择（或两者）：我建议：横排 = 最近 DSH 会话（点一下切），「＋ 新对话」旁边放 preset 下拉。
3. 「小 agent」（找东西/建日程的小活）要不要保留为 DSH 之外的小助手？DSH 本身也能干（有 MCP 工具），建议**全走 DSH**，不自研第二套。
4. 是否把旧自研 `ai.rs` 完全删掉（我建议 N4 删）？

—— 出处都在 `$DSH_INSTALL_DIR/docs/user/session-control.zh.md`、`@deepseek-ai/dsh-api-session-controller/README.zh.md` 和 `cordis_inspect` 的 host Service 目录（本机 0.3.0-rc.5）。
