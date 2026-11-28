# AI 审批（移植自 Fly Island）

在岛仔上批准 Claude Code / Codex 的工具调用。agent 要跑一条命令、改一个文件、访问一个网址时，
卡片弹在屏幕顶部，点「允许 / 拒绝 / 总是允许 / 去终端」，它的终端才继续。

代码在 `src/agent_approval/`，来源是 [flyl1u/fly-island](https://github.com/flyl1u/fly-island) 的
`src-tauri/src/agent_approval/` 与 `agent_status/{claude_hooks,codex_hooks}.rs`，按 GPL-3.0 移植
（见 `NOTICE`）。

## 它怎么工作

```
Claude Code ──HTTP 钩子──┐
                        ├──▶ 127.0.0.1:47833 ──▶ 岛仔队列 ──▶ 卡片小窗
Codex ──PowerShell 转发──┘        ▲                              │
                                 └────── 允许 / 拒绝 / 去终端 ◀──┘
```

1. `agent-approval.json` 里存端口和 64 位十六进制令牌，钩子带着它们，所以重启不变。
2. Claude Code 用**原生 HTTP 钩子**（`PermissionRequest`、`PreToolUse`+`AskUserQuestion`），
   钩子会把连接挂住，等岛仔回答。
3. Codex 没有 HTTP 钩子，用 `scripts/daozai-agent-approval.ps1` 转发；它每次运行都读旁边的配置，
   换了端口不用重装。
4. 还有一组**活动钩子**（`PostToolUse`、`Stop` 等）用 `curl.exe` 在后台打点：新的 Claude Code
   在钩子等待时也会显示自己的提示，用户在终端答完它不会关连接，靠这条把卡片收掉。

## 端点

| 路径 | 谁发 | 作用 |
| --- | --- | --- |
| `POST /claude/permission-request` | Claude Code 钩子 | 审批一个工具调用 |
| `POST /claude/ask-user-question` | Claude Code `PreToolUse` | 回答 AskUserQuestion |
| `POST /claude/activity` | Claude Code 活动钩子 | 会话往前走了，收卡片 |
| `POST /codex/permission-request` | Codex 转发脚本 | 审批一个工具调用 |

回答格式照 Claude Code 的钩子约定（`hookSpecificOutput.decision` / `updatedInput`）；
`{}` 表示交回终端，agent 照常自己问。

## 安全边界

- 只绑 `127.0.0.1`，并且**检查 `Origin` 必须为空**（拒绝网页发起的请求）、`Host` 必须是
  `127.0.0.1:端口` 或 `localhost:端口`（DNS 重绑定伪造不出来）、`Authorization: Bearer <令牌>`
  且按常数时间比较。
- 请求体上限 4 MiB，请求头 64 个，单行 8 KiB，先读完再回答。
- 等待上限 120 秒；超时、岛仔退出、agent 挂断（终端里按 Esc）都交回终端，不会把 agent 卡死。
- 卡片出现后 500 ms 内不能点，避免正在进行的点击顺手替你做决定；快捷键同理。
- 「总是允许」的规则只写进**本轮会话**（`destination: session`），不改用户的设置文件。
- 钩子只动自己写的那几条（靠 `X-Daozai-Hook: daozai-agent-*` 头和脚本路径签名识别），
  用户自己的钩子原样保留。

## 怎么开

设置 → 通用 → **AI 审批**，打开即装上 Claude Code 与 Codex 的钩子；关掉即摘掉。
状态行会显示端口与钩子状态。

设置存在 `%APPDATA%\Daozai\settings.txt` 的 `agent_approval=1`；
端点配置在 `%APPDATA%\Daozai\agent-approval.json`，脚本在 `%APPDATA%\Daozai\scripts\`。

## 快捷键

卡片能点之后（出现 500 ms 后）：

| 键 | 作用 |
| --- | --- |
| `Ctrl+Alt+Y` | 允许 |
| `Ctrl+Alt+N` | 拒绝 |
| `Ctrl+Alt+T` | 去终端 |

只在这张卡片显示期间注册，其余时间这几个键属于别的程序。

## 手动验收

1. 打开开关，`%USERPROFILE%\.claude\settings.json` 里应出现三条带 `X-Daozai-Hook` 的钩子，
   `.codex\config.toml` 末尾出现 `# BEGIN Daozai Agent Approval` 段。
2. 在 Claude Code 里让它执行 `del` 一个文件或 `npm install` 之类会触发确认的命令。
3. 屏幕顶部应弹出卡片，显示项目名和命令；点「不允许」→ 终端显示被拒；点「允许」→ 命令执行。
4. 在终端里按 Esc 中断：卡片应自行消失。
5. 关掉开关：`settings.json` 里我们的钩子消失，用户自己的钩子还在。

## 和上游的差异

- 上游把卡片画在「Agent 页」里，岛仔没有这个页面体系（`PAGE_NAMES` 是硬编码的 11 页），
  所以这里做成**独立的小窗**，不参与岛体的形变与排版计算，也就不跟上游的 `app.rs` 抢同一段代码。
- 上游的会话列表、额度环、Agent 页状态机没有一起移植；本模块只做「审批」这一件事。
  会话上下文暂时用 `cwd` 的最后一段做标题。

## 后续可移植（未做）

见仓库根目录的移植计划：Agent 会话追踪（`agent_status`）、快捷翻译（`translation`）、
截图与 OCR（`screenshot`）、Telegram 通知、配置导入导出。
