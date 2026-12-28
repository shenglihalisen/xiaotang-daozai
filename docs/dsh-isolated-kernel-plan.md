# 岛仔 AI 助手独立内核方案（与主 DSH 解耦）

> ⚠️ **历史方案文档，已被后续实现取代。最终状态请看仓库根 `HANDOFF.md`。** 下面 Round 10 的「ai_native 仍接主 DSH 插件」等描述是中间状态；最终已由 `src/dsh_sdk.rs` 的独立 `daozai-sdk` stdio JSON-RPC 内核取代，主 DSH 的 `dsh_*` 转发已 no-op。

> 2026-12-27。小蛋糕：**「把他独立出来，不要和 dsh 共用一个内核」**。

## 现状（要拆掉的耦合）

- AI 分栏的 `ai_native` 走的是 `@daozai/deepseek-harness` 插件，在**主 DSH desktop profile 的 Host 进程**里调 `ctx.sessionController`。
- 所以它和主 DSH 共用：同一 Host 内核、同一 session store（DSH 会话列表里能看到）、同一套 settings/插件/credential/模型目录。
- `@daozai/dsh-slim-preset` 也装在 `~/.dsh/profiles/desktop`。
- 结果：主 DSH 退出/升级/改配置会连带 AI 助手；两边的会话混在一起；「独立」无从谈起。

## 目标架构

```
岛仔 daozai.exe
 ├─ Workbench「AI 助手」draw_ai_native（UI 不动，DSH 同款）
 ├─ DaozaiKernel 管理器（Rust）：拉起 / 健康检查 / 退出时 kill
 │      └─ 子进程：独立 DSH 内核（SDK stdio JSON-RPC）
 │            DSH_HOME = %APPDATA%\Daozai\dsh-home
 │            profile   = daozai   （只含 daozai 需要的 bundle）
 │            自己的 sessions/、自己的 settings、自己的日志
 └─ 原有通知桥 @daozai/deepseek-harness → 只发状态/审批提醒，不再承载 AI 对话
```

- **独立数据目录**：`%APPDATA%\Daozai\dsh-home`（不是 `~/.dsh`）；`%APPDATA%\Daozai\dsh-home\profiles\daozai\` 自己的 cordis.patch.yml / sessions/ / .credentials。
- **独立进程**：由岛仔按需启动的 `dsh --profile daozai`（走 shipped `@deepseek-ai/dsh-sdk-app` 的 stdio JSON-RPC：sdk/minimal 的 profile 模板）——一个岛仔实例一个内核，退出岛仔即 kill；与主 DSH 的 process/host 无关。
- **独立 session store**：AI 分栏只列这个内核的 session，不会污染/读取你主 DSH 的会话。
- **独立插件集**：该 profile 只有 `dsh-sdk-app`（最小核心）+ `daozai-slim` preset（bundle 从仓库 `integrations/daozai-slim-preset` 装进这个 profile，不再装 desktop）。
- **主 DSH 侧**：`@daozai/dsh-slim-preset` 从 desktop profile 移除；`@daozai/deepseek-harness` 的 `dsh_*` bridge 不用来聊天（通知桥照旧：状态/审批提醒）。

## 传输 / 状态

- 子进程协议：`@deepseek-ai/dsh-sdk-app` 的 stdio JSON-RPC（JSON line；`initialize`→ `session/new`/`session/prompt`/事件订阅）。
- 岛仔仍沿用 `ai_native.rs` 的 DTO：`NativeSession` / `NativeEvent` / `DshState` / `DshCommand`（`dsh_sessions`/`dsh_state`/`dsh_event`/`dsh_command_result`/`poll_dsh_command` 这五个语义原封不动，只是来源从主 DSH 插件换成 岛仔自己的子进程）。
- 新增 `src/dsh_kernel.rs`：`Kernel { child: Child, stdin, reader thread, rx: Receiver<Value> }`；`ensure_started()`、`send(Request)`、`kill_on_drop`；`--shutdown` 时 kill。

## 落地步骤

| 步 | 做什么 |
|---|---|
| K0 | 新建 `%APPDATA%\Daozai\dsh-home`，用 `dsh --profile daozai --from-default-profile sdk-minimal` 造独立 profile；装 `@daozai/dsh-slim-preset` 到它 |
| K1 | 写 `src/dsh_kernel.rs`：spawn `dsh --profile daozai`（stdio）、退出时清进程；把 `ai_native` 的输入接到子进程 JSON-RPC |
| K2 | `draw_ai_native` 改为从不共享的 `ai_native`（同接口），`native sessions` 只来自岛仔内核 |
| K3 | 把 `@daozai/dsh-slim-preset` 从 desktop profile 卸载（`plugin_manager remove_bundle`），`dsh_*` bridge 只留通知 |
| K4 | 测试：单测 `dsh_kernel` spawn/stop; 真渲染 4 张不变；杀主 DSH 后 AI 助手仍可用（独立验证） |

## 验证标准

1. 主 DSH desktop 的 session 列表看不到 / 不读岛仔 AI 的会话；岛仔 AI 的列表也只有自己的。
2. 退出主 DSH（关闭 DeepSeek Harness 窗口）→ 岛仔 AI 分栏照常能发消息。
3. 岛仔退出 → 独立内核进程也被清掉（无残留 dsh 子进程）。
4. 删除/损坏主 DSH 的配置不影响 `%APPDATA%\Daozai\dsh-home`。


## 状态（Round 10）
- K0 完成：独立 %APPDATA%\\Daozai\\dsh-home\\profiles\\daozai，daozai-slim preset 已装。
- dsh_web.rs 可起独立 dsh web（dsh web: http://127.0.0.1:<port>/?token=…，实测 200）。
- ❌ 未完成：i_native 的 dsh_sessions/dsh_event 等仍从主 DSH 的 @daozai/deepseek-harness 插件来（同主 DSH 的 session store）——要切到独立内核的 HTTP/SDK 数据源。
- WebView2 套壳已按小蛋糕要求撤回（42fc223）；UI 已改原生 egui。
