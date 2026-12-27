# DSH 原生桥接契约 v1（DSH 插件 ↔ 岛仔）

> 2026-12-27。**两边都必须按这份契约实现**。改代码前先读它。
> 背景/为什么：[dsh-native-integration-plan.md](./dsh-native-integration-plan.md)。

## 0. 双方与现有通道

- **DSH 端（A）**：`integrations/deepseek-harness/index.mjs`（装到 `~/.dsh/daozai-harness-adapter/index.mjs`，DSH Host 插件 `@daozai/deepseek-harness`）。已有 `query(request)`（`transport.mjs`）→ 岛仔的 plugin-notice 本地 HTTP；已有 `ctx.agents`、`ctx.sessionController` 可拿。
- **岛仔端（B）**：`src/plugin_notice.rs` 的 `Action`（serde `method` snake_case）+ 新 `src/ai_native.rs` 数据层 + `src/office/tabs.rs` 的 `draw_ai`。
- 所有 `query()` JSON 都自动带 `version/source/token`，别自己拼。
- 字段名一律 **snake_case**。帧 ≤128KiB；每字符串 ≤ 4000 字符（`clip`）。
- DSH 端 timer 复用现有 400ms 的 input tick（不要另开 timer）。
- **两边都不得改对方文件**：A 只改 `integrations/deepseek-harness/**`；B 只改 `src/**`。

## 1. DSH → 岛仔（plugin 调 `query(...)` 推，岛仔回 `{"ok":true}` 即可）

### 1.1 `dsh_sessions` — 会话列表快照
每 4 个 tick（约 1.6s）一次，或在收到 `list` 命令后立即一次。最多 20 条，按 `updated_at` 降序。
```json
{"method":"dsh_sessions","sessions":[
  {"id":"session-id","title":"会话标题","cwd":"D:\\x","running":false,
   "updated_at":1760000000,"blank":false,"agent_preset":"daozai-slim"}
]}
```
- 数据源 `ctx.sessionController.list({}, signal)`；每项 `sessionId, updatedAt, running, blank, cwd, agentPreset?`。
- `title`：`ctx.sessionTitle.get(session)?.title`（若有）或 `projections.values.title` 或 `""`（别抛）。
- `agent_preset`：`sessionController.presetForSession(session)` 或 item `agentPreset`；取不到 `null`。

### 1.2 `dsh_state` — 选中会话状态
```json
{"method":"dsh_state","session_id":"...","cursor":12,"active":true,"running":false,
 "queue":0,"pending_input":[]}
```
- `cursor`= `SessionState.cursor`；`active`/`running` 原样；`queue`= queue 数组长度（null→0）；`pending_input`= `SessionState.pendingInput` 原样（"approval"/"question"/"other"）。

### 1.3 `dsh_event` — 一条事件（统一 DTO）
```json
{"method":"dsh_event","session_id":"...","seq":42,"kind":"text","text":"...",
 "name":"bash","call_id":"c1","args":"...","is_error":false}
```
`kind` ∈ `turn_start | text | reasoning | tool_call | tool_result | turn_end | error`。
映射（从 `ctx.on('session/event', (session,event)=>…)`）：
- `turn/start` → `{kind:"turn_start"}`；`turn/end` → `{kind:"turn_end", text: data.reason?.kind ?? ""}`
- `assistant/message` → `{kind:"text", text: content 里 type==='text' 的 block 拼接}`
- `assistant/attempt` → `{kind:"reasoning", text: ...}`（可选）
- `tool/call` → `{kind:"tool_call", name:data.name, call_id:data.callId, args:clip(data.arguments, 500)}`
- `tool/result` → `{kind:"tool_result", call_id:data.message?.toolCallId, is_error:data.message?.isError===true, text:clip(...,500)}`
- 其它忽略。
只处理 root session（`session.header.origin !== 'subagent'`）。每事件都带 `seq=event.seq`。

### 1.4 `dsh_command_result` — 命令回执
```json
{"method":"dsh_command_result","id":"dsh-1","ok":true,"result":{...}}
{"method":"dsh_command_result","id":"dsh-1","ok":false,"error":"一句话原因"}
```

## 2. 岛仔 → DSH：命令拉取 `poll_dsh_command`

DSH 端每 400ms（同一个 tick）调 `query({method:'poll_dsh_command'})`，岛仔回：
```json
{"command": null}
```
或
```json
{"command":{"id":"dsh-1","kind":"list"}}
```

### 2.1 命令表（v1 只要这 5 个）

| kind | 请求字段 | DSH 端做 | result 应含 |
|---|---|---|---|
| `list` | — | `ctx.sessionController.list({}, signal)` → 回 `dsh_sessions` | `{}`（可空） |
| `read` | `session_id`, `after_seq`(number, 可省=0), `max`(可省=200) | `ctx.sessionController.events({address:{kind:'session',sessionId}, ...}, signal)`（page）→ 把 records 转 DTO，立刻 `dsh_command_result{result:{events:[…DTO同1.3…], has_more, cursor}}` | `{events:[…], "has_more":false, "cursor":123}` |
| `create` | `cwd`(可省), `agent_preset`(可省, 默认 `daozai-slim`) | `ctx.sessionController.create({cwd, agentPreset})` → result `{session_id, agent_preset}`；并立刻发一次 `dsh_sessions` | `{"session_id":"...","agent_preset":"daozai-slim"}` |
| `prompt` | `session_id`, `text`, `request_id` | `ctx.sessionController.prompt({requestId:request_id, sessionId:session_id, mode:'queue', content:[{type:'text',text}], clientTimeZone:'Asia/Shanghai'})` | `{"accepted":true}` |
| `cancel` | `session_id` | `ctx.sessionController.cancel({sessionId})` | `{"accepted":true}` |

- 每拿到命令先回 `dsh_command_result`；`ok:false` 的 `error` 必须是中文短句（给 UI 显示）。
- 未知 kind → `ok:false,error:"未知命令"`。
- 命令串行，一次只 pull 一条（岛仔只给一条）。

## 3. 岛仔端（B）的状态机（`src/ai_native.rs`）

```rust
pub struct NativeSession { pub id: String, pub title: String, pub cwd: Option<String>,
  pub running: bool, pub updated_at: i64, pub blank: bool, pub agent_preset: Option<String> }
pub struct NativeState {
  pub sessions: Vec<NativeSession>,        // 来自 dsh_sessions
  pub selected: Option<String>,             // 当前看/聊的 session id
  pub messages: Vec<NativeEvent>,           // 来自 dsh_event / read result
  pub cursor: i64,                          // 已收到的最大 seq（去重用）
  pub state: DshState,                      // 1.2
  pub pending_command: Option<DshCommand>,  // 等 poll_dsh_command 取走
  pub busy: bool, ...
}
pub struct NativeEvent { pub seq: i64, pub kind: String, pub text: String,
  pub name: String, pub call_id: String, pub args: String, pub is_error: bool }
```

- `apply_sessions(list)` / `apply_state(...)` / `apply_event(ev)`（**seq <= cursor 的丢弃**；seq 有缺口时把 `pending_command` 设成 `read{session_id, after_seq:cursor}` 请求补齐，不瞎填） / `apply_event_list(events,has_more,cursor)` / `apply_command_result(id, ok, result, error)`。
- 选会话 `select(session_id)`：清 messages/cursor，入队 `read after_seq:0`。
- 发消息 `submit(text)`：入队 `prompt`（`request_id` 用自增 `dsh-<n>` 或随机；新消息本地先显示）。
- 新对话 `new_chat()`：入队 `create{agent_preset:"daozai-slim"}`。
- 停止 `stop()`：入队 `cancel{selected}`。
- 取命令：`take_command()`（给 plugin_notice 的 `poll_dsh_command` 回答用）。
- **测试**：至少 4 个单测（sessions 更新、seq 去重、gap 触发 read、create result 设 selected）。

## 4. 必须通过的最小验收

1. DSH 插件 `node --check index.mjs` 过；tick 里不会 `await` 卡死（timeout 沿用 transport 750ms 的 query）。
2. 岛仔 `cargo check --features record --lib` 0 errors；`ai_native::tests` 全过。
3. 契约新增的 method 字符串完全一致（大小写/下划线）：`dsh_sessions, dsh_state, dsh_event, dsh_command_result, poll_dsh_command`。

## 5. 不做（v1 明确出界）

- `select_model`、`rename`、`fork`、attachments、assistant-stream 逐字、subagent 地址 —— 后续加。
- 不改 `std`/`daozai-slim` preset 的 plugin 清单。
