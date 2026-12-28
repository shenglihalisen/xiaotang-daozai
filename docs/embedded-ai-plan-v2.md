# 岛仔内嵌 AI · 功能完善版（v2）

> ⚠️ **历史方案文档，已过时。当前 AI 实现请看仓库根 `HANDOFF.md` 与 `src/dsh_sdk.rs`。** 本文仅保留架构参考。
>
> 2026-12-26。取代 [embedded-ai-plan.md](./embedded-ai-plan.md) 的 v1（v1 仍是基础架构参考）。**已由 [embedded-ai-plan-v3.md](./embedded-ai-plan-v3.md) 迭代（双轨：本地 Agent 聚合 + 小助手）**，本文的「小助手」部分照用。
> 背景变化：手表语音链路已删（`/w/voice` 等全没了），**手表键盘**成为手表文字的正式输入：`/w/input` → input 队列；
> 另外 `watch6-recorder` 的录音未来可以转文字送进来。本文把「岛仔自己的 AI」从最小闭环补成一套完整功能。

## 0. 一句话

岛仔里自带一个**能听懂人话、会调 MCP 工具**的小 AI：岛内面板打一句话 / 手表键盘发一句话 →
LLM（OpenAI 兼容）想清楚要做什么 → 通过 MCP 调 `add_todo`、`find_files`、`focus_timer` … 去操作岛仔 →
一句话告诉你结果；超出能力的事可以一键**转给 DSH**。

## 1. 较 v1 的变化（功能增量）

| # | 增量 | 说明 |
|---|---|---|
| 1 | **输入统一** | 岛内输入框 + 手表键盘 `/w/input` 共用一条 `input` 队列。`input_target` 新增虚拟目标 `daozai-ai`（岛仔 AI）；选它就交给内嵌 AI，不选照旧给 DSH 会话。|
| 2 | **输入路由器** | 三档：① 本地快命令（不花 token）② 岛仔 AI（LLM+MCP）③ 转 DSH 会话。用户/设置可切换默认档。|
| 3 | **工具扩容** | v1 只有 add_todo/list_calendar/focus_timer/find_files；v2 列了完整工具目录（读/写/界面/文件/系统）并每项配权限位。|
| 4 | **短对话记忆** | 保留最近 8 轮（内存 ring，不落盘）。支持「再来一个」「改成下午4点」这类指代。|
| 5 | **确认 + 撤销** | 写操作默认「先预览后执行」（可设免确认）；执行后 5 秒内可「撤销」。|
| 6 | **多步串行** | 一句话可触发多个工具调用（e.g. 加待办 + 开始 25 分钟专注），最多 4 步。|
| 7 | **快捷指令** | 无 LLM 也能用的本地命令：「今日待办」「开始 25 分钟专注」「打开待办页」…（LLM 挂掉时的兜底）。|
| 8 | **结果卡** | 岛内显示：做了什么（工具名+结果）＋一句话总结；可「重看上次」。|
| 9 | **模型可配** | 默认 DeepSeek 官方；可换 OpenAI 兼容网关/本机 Ollama。无 API Key 也能用本地快命令。|
| 10 | **成本/隐私** | 只发必要内容（user 文本 + tool schema），不自动上传文件内容；日志不记原文。|

## 2. 输入与路由（新）

```
                       ┌─ 岛内 AI 面板输入框（热键 Ctrl+Shift+A）
输入（一句话） ────────┤
                       └─ 手表键盘 POST /w/input {text,target}
                                │
                                ▼
                       input 队列（现有 InputState 的 job）
                                │
                    ┌───────────┴───────────┐
                    │   input_target = ?      │
                    └───────────┬───────────┘
                                │
      ┌─────────────────────────┼─────────────────────────────┐
      ▼                         ▼                             ▼
  本地快命令（规则匹配）     岛仔 AI（LLM + MCP）          DSH 会话（现有 poll_input_commit → followup）
      命中→直接执行          可读可写岛仔                （没选就默认最近会话）
      没命中→转岛仔 AI
```

- `input_target` 接受 `"daozai-ai"` 这个虚拟 id（不需要插件上报）；其它 id 仍须在 `input_sessions` 里。
- 新增设置：`ai_route`：`auto`（默认：快命令→岛仔AI）/ `ai` / `dsh`。`auto` 时没配 API Key 就只试快命令。
- 手表键盘的目标轮换列表变为：`自动（最近会话）` → `岛仔 AI` → 各 DSH 会话…

### 本地快命令（不调 LLM，规则表）

| 说/打 | 动作 |
|---|---|
| `今日待办` / `看下今天` | 读待办+日程并显示 |
| `开始 25 分钟专注` / `专注 25 分钟` | `focus_timer start 25` |
| `暂停专注` / `继续专注` / `重置专注` | focus_timer 对应 action |
| `打开待办页` / `打开日历页` / `打开设置` | `open_page` |
| `打开音乐` / `下一首` / `暂停` / `播放` | media 控制 |
| `静音` / `音量 50` | volume |
| `找一下 <关键词>` | find_files |

匹配规则：精确前缀 + 简单数字提取（正则）。没命中→走岛仔 AI。

## 3. 工具目录（v2）

**现有（已实现，直接复用）**：`add_todo`（todo_write）、`list_calendar`（calendar_read）、`focus_timer`（focus_control）。
**v2 新增**（在 `src/mcp.rs` 里加 `Request` 变体 + `tool_list` 项 + 权限位）：

| 工具 | 入参 | 读/写 | 权限位 | 说明 |
|---|---|---|---|---|
| `list_todos` | `{date?}` | 读 | todo_read | 今日/某日待办（现在 mcp 没有读待办的工具！）|
| `complete_todo` | `{id}` | 写 | todo_write | 勾选完成/取消 |
| `find_files` | `{query, root?, limit?}` | 读 | files_read | 见 v1 §7.2；有界遍历（深度8、2万项、1.2s）|
| `read_text_file` | `{path, max_bytes?}` | 读 | files_read | 只读允许根内的文本，≤8KB、脱敏显示 |
| `open_page` | `{page: "todo"\|"calendar"\|"focus"\|"settings"\|"music"\|"today"}` | 界面 | island_control | 切到该页 |
| `media_control` | `{action:"play"\|"pause"\|"next"\|"prev"}` | 界面 | island_control | 现有 `/w/media` 的 MCP 版 |
| `set_volume` | `{level? 0-100, muted?}` | 界面 | island_control | |
| `show_notice` | `{text}` | 界面 | island_control | 岛上一句提示（3 秒）|
| `get_state` | `{}` | 读 | 无（基础）| 当前：待办数/日程数/前台/音量/专注状态 |

*权限位*= `settings.mcp.*` 里新增 `todo_read, files_read, island_control`。默认 false — 和现有一样，AI 没权限就拒绝（返回 `denied`，模型如实说「权限没开」）。
**白名单**只放上表 + 现有 3 个；其他 MCP 工具（以后外部加的）默认不给 AI。

## 4. 「理解意思」要支持的事（示例）

| 你（打/说） | 岛仔 AI 做的事 |
|---|---|
| 明天下午三点提醒我开会 | `add_todo{text:"开会", remind_at:"2026-12-27 15:00"}` |
| 我周报还没写，周五提醒我 | `add_todo{text:"写周报", remind_at:"2027-01-01 09:00"}`（按当前日期推）|
| 今天还有啥事 | `list_todos` + `list_calendar` → 汇总一句 |
| 「开会那个提醒改到四点」 | 读 list_todos → 找到 → 说「已把 15:00 的『开会』改到 16:00」→ 改（需要 update_todo/delete+add）|
| 找一下 watch 的方案文档 | `find_files{query:"watch"}` → 列 2-3 条路径 |
| 帮我看看 D 盘那个报销单 | `find_files` → `read_text_file` 摘要（有权限且项目内）|
| 开始 25 分钟专注 | `focus_timer{action:"start",minutes:25}` |
| 打开待办页 | `open_page{page:"todo"}` |
| 把声音调到 30 | `set_volume{level:30}` |
| 下午两点提醒我给妈妈打电话，顺便开始 25 分钟专注 | `add_todo` → `focus_timer` 两个工具 call |
| 「今天有什么安排」后面接「哪个先？」 | 用上轮结果回答（短上下文）|

超出能力（比如「帮我写个 Python 爬虫」）：AI 回「这事超出我的工具范围，要不要转给 DSH？」→ 用户点/说「转」→ 把这句话送到 DSH 的最近会话（`input_target` 的 DSH 通道）。

## 5. 记忆（短）

- **内存 ring**：最近 8 条 user/assistant 文本 + 最后一次工具结果摘要（≤2k 字）。不写盘；面板关掉/重启进程即清空。
- 每个 request 组 messages：system(人设+时间+工具规则) → 最近 4 轮 → 当前 user。
- 「新对话」按钮清空。
- 不向量化、不建库（v1 的 non-goal 不变）。

## 6. 确认与撤销

- `ai_confirm_writes`（默认 **true**）：工具属于写（add_todo/complete_todo/set_volume 等）时，先在面板显示
  「要执行：add_todo(text=开会, remind_at=…)，[执行]/[取消]」→ 用户点「执行」才真的 call MCP。
  读/查类（list_*, find_files, get_state）不确认，直接调。
- 设置可关（`false` = 一句话直接做）。
- 撤销：对 add_todo 好做——记住返回值 id，5 秒内「撤销」→ `delete_todo(id)`（新工具，同 todo_write 权限）。
- 无确认的写入在日志记 `ai.log`。

## 7. 界面（岛内）

- 入口：**热键 Ctrl+Shift+A** 的覆盖面板（同翻译窗的做法，**不新增第 15 页**，避免页面数组迁移）+ 设置页「AI 助手 → 打开」按钮。
- 面板元素：输入框（一行为主，回车发送）｜发送/取消｜状态「思考中… / 调工具 add_todo… / 完成」｜结果一句｜
  工具记录（`add_todo ✓` 小字）｜确认条｜「重看上次」｜「转 DSH」。
- 结果卡：关闭后可在岛上的通知条（现有 notification/下条）显示 3 秒。
- 手表键盘：`input_target=daozai-ai`，发送后手表状态走现有 input 状态机：`正在发给 AI…` → `已发送：…`。
- 大字体跟随现有设置。

## 8. 模型 / 配置

- 设置页新增「AI 助手」区：
  - `ai_enabled` (默认 false)
  - `ai_base_url` 默认 `https://api.deepseek.com`；`ai_model` 默认 `deepseek-chat`
  - `ai_api_key` → 只存 Windows 凭据管理器 (`Daozai.ai`)
  - `ai_route`：auto / ai / dsh
  - `ai_confirm_writes` 默认 true
  - `ai_file_roots` 默认 桌面/文档/下载 (JSON 列)
  - 工具权限：复用 MCP 的检查框 + 新增的 todo_read / files_read / island_control
- 请求：`POST {base}/chat/completions`, `messages`, `tools`(OpenAI function schema), `tool_choice:"auto"`,
  `max_tokens:512`, `temperature:0.2`, `stream:false`。响应 `tool_calls[].function.arguments`（JSON 字符串）。
- 备份：若 base_url 指向 localhost（Ollama 等）不发 API Key。
- 限流：同一时刻只一个 AI 运行；每分钟最多 10 次（本地计数）。

## 9. 架构（模块）

沿用 v1 的 `src/ai/{mod,llm,mcp_client,ui}.rs`，v2 内部分层：

```
src/ai/mod.rs      AiState { enabled, history ring, pending confirm, last result }
                   Router: try_quick_command(text) -> Option<Action>; else run_agent(text)
src/ai/agent.rs    Agent run: system prompt + history → llm.chat → handle tool_calls → ... (max 4)
src/ai/llm.rs      OpenAI 兼容 client (ureq), timeouts, 401 handling, token usage parse
src/ai/tools.rs    从 MCP tools/list 过滤白名单；把工具 schema → OpenAI tools 格式
src/ai/mcp_client.rs  spawn daozai.exe --mcp, JSON-RPC stdio（同 v1 §6）
src/ai/ui.rs       覆盖面板
src/mcp.rs         +上面新增 8 个工具 & 权限位
```

**并发**：AI 在后台线程跑；结果用 `mpsc` 回到 UI 线程（egui `ctx.request_repaint`）。取消按钮 → 丢弃结果（线程可继续但 UI 不再等）。
**超时**：LLM 单次 30s，整轮 60s，MCP 单次 4s。
**错误**：API key 无 / 401 → 提示去设置；MCP 起不来 → 提示「设置 → 通用 → MCP 接入」服务没开；工具 denied → 模型如实说。

## 10. 快捷指令 / 无网兜底

`ai_route=auto` 时：无 API Key 也能用 §2 的本地快命令；状态条显示「（没配 AI Key，只用了快捷命令）」。
有 Key 时快命令优先命中（省 token），没命中才 LLM。

## 11. 测试

- 单测：quick command 表；router 三档；`ai::agent` mock LLM（tool_calls → 最终文本）；白名单过滤；
  确认流程（写操作两步）；撤销；短上下文（「再来一个」）。
- mcp 工具：`list_todos/complete_todo/open_page/media_control/set_volume/show_notice/get_state/find_files` 各一条（越权/d e n i e d）。
- UI：热键开面板、发送、显示结果、确认条、转 DSH。
- 手测：真实 DeepSeek 说「明天下午三点提醒我开会」→ 待办真的出现。
- 回归：现有 2177 个测试通过。

## 12. 里程碑（更新）

| 阶段 | 内容 |
|---|---|
| P0 (半天) | `list_todos`/`complete_todo`/`get_state` 等读工具 + mcp 权限位（先把 MCP 工具补齐）|
| P1 (1天) | `ai::llm` + `ai::mcp_client` + `Agent` 循环，mock 测 |
| P2 (1天) | 覆盖面板 + 设置页 + API Key 存凭据 |
| P3 (0.5天) | 确认/撤销 + 快捷命令 + 路由 + 手表 `daozai-ai` target |
| P4 (0.5天) | 真实验收 + 日志打磨 |

## 13. 仍需拍板（v1 的 4 个 + 新）

1. LLM 用 DeepSeek 官方（要 key）还是本机 Magpie 网关 `http://127.0.0.1:3425/v1`？
2. 找文件根目录默认（桌面/文档/下载）行不行？
3. 写操作「先确认」默认开？
4. 面板入口热键 Ctrl+Shift+A 行？
5. 新增权限位默认全关（要用户手动勾）可以吗？
