# DSH 插件 ↔ 岛仔 审批契约 v1

写 DSH 插件那一侧之前先读这一份。岛仔这一侧已经实现完毕，你可以对着真端点调通再写插件。

## 0. 一句话

DSH 插件在**工具即将执行、等待用户批准**的那一刻，把请求 POST 给岛仔的本地端点并挂住，
岛仔弹卡片，用户点了「允许/拒绝」，插件拿到决定后交回 DSH；**任何异常都必须回落到 DSH 自己的审批弹窗**，
绝不允许因为岛仔挂着、超时、报错就默认放行。

## 1. 端点

```
POST http://127.0.0.1:47833/dsh/permission-request
```

端口和令牌从岛仔的配置里读，**不要硬编码**：

```
%APPDATA%\Daozai\agent-approval.json
{ "port": 47833, "token": "<64 位十六进制>" }
```

- 端口可能因占用而变（岛仔会换一个空闲端口并重写这个文件），所以**每次请求前读一次**，或者缓存 + 文件变更时重读。
- 若文件不存在 → 岛仔没装或没跑过 → 直接回落，不要重试。
- 令牌变了说明岛仔重置过配置，插件重新读即可，不需要用户操作。

请求头必须齐：

```http
POST /dsh/permission-request HTTP/1.1
Host: 127.0.0.1:47833
Authorization: Bearer <token>
Content-Type: application/json
Content-Length: <n>
```

- **不要带 `Origin` 头**（带了会被 403，这是防网页伪造）。
- `Host` 必须是 `127.0.0.1:<port>` 或 `localhost:<port>`，别用 `[::1]`。

## 2. 请求体

```json
{
  "apiVersion": 1,
  "sessionId": "ses_01J...",
  "cwd": "D:\\work\\demo",
  "toolName": "shell",
  "toolInput": { "command": "npm test", "description": "跑测试" },
  "summary": "npm test",
  "suggestions": ["shell:npm test:*"]
}
```

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `apiVersion` | 是 | 固定 `1`。岛仔不认识的值回 `400`，插件应回落 |
| `sessionId` | 是 | DSH 的会话 id。岛仔按它排队：同一会话同时只显示一张卡片 |
| `toolName` | 是 | 工具名，原样显示 |
| `cwd` | 否 | 工作目录，用来在卡片上显示项目名 |
| `toolInput` | 是 | 工具参数，**原样**传给岛仔。岛仔只做展示：优先取 `command`/`cmd`，其次 `file_path`/`path`，再次 `url`，都没有就显示截断的 JSON |
| `summary` | 否 | 插件已知的一句话摘要。给了就优先显示，比岛仔自己猜的准 |
| `suggestions` | 否 | 「总是允许」要用的规则，**格式由插件定义**，岛仔只做两件事：判断「有没有」决定显不显示按钮；选择后**原样回传**。DSH 侧自己解释 |

**不要发送**：完整对话记录、环境变量、任何密钥、剪贴板内容。岛仔只需要能看懂「要执行什么」的最小信息。

## 3. 响应

`200` + JSON：

```json
{ "decision": "allow" }
```

| `decision` | 含义 | 插件必须做什么 |
| --- | --- | --- |
| `allow` | 用户在岛上点了允许 | 按 DSH 的「允许一次」语义继续执行 |
| `deny` | 用户点了拒绝 | 按 DSH 的「拒绝」语义中止；`message` 可显示给模型 |
| `allowAlways` | 用户点了「总是允许」 | 用回传的 `suggestions` 建立会话级规则，然后执行 |
| `terminal` | 用户点了「去终端处理」 | **必须在 DSH 自己的审批弹窗里重新问**，等于这次岛上没参与 |

`allowAlways` 时带 `suggestions`：**原样**是插件发来的那个数组，岛仔没改过内容，只保证「用户点了才回传」。
插件回传后应把规则限定在**本轮会话**，不要写进全局配置——用户点的是「这次都允许」，不是「以后永远允许」。

`deny` 时可能带 `message`（字符串，用户可选填）。没有就自己给一句默认的。

### 必须回落成「DSH 原生审批」的情况

| 情况 | 判定 |
| --- | --- |
| 连接失败 / 连接被拒 | 探测 300 ms 内连不上就当岛仔没开 |
| HTTP `401` / `403` | 令牌不对或不是本机请求；**不要重试**，回落 |
| HTTP `400` / `404` / `405` | 契约不匹配（版本或路径），回落 |
| HTTP `413` | 请求体超过 4 MiB，回落（并考虑不要发这么大的参数） |
| 响应不是 JSON，或缺 `decision` | 回落 |
| `decision` 是不认识的值 | 回落 |
| 超时（建议 140 秒） | 回落 |

**回落 = 走 DSH 自己的审批流程，用户会看到 DSH 的弹窗。** 不允许把失败当成 `allow`。

### 时序（重要）

- 岛仔最多等 **120 秒**。超过就把决定权交回插件（你收到的是 `{"decision":"terminal"}` 或直接超时）。
- 插件侧建议等 **140 秒**：留 20 秒余量，保证「岛仔先放弃、插件后放弃」，用户不会看到两边都卡着。
- 用户在 DSH 终端里自己处理掉（比如按了 Esc）：岛仔**察觉不到**。如果你知道这个事件，可以调一次
  `/dsh/activity`（见 §5）把卡片收掉；不知道就等超时，卡片会自己消失，不影响功能。

### 并发

- 岛仔自己按 `sessionId` 排队，插件**不需要**自己限流。
- 不同会话可以并发，各显示一张卡片。
- 同一个 `sessionId` 的第二个请求会排队等第一张卡片关掉才显示——这是设计，不是 bug。

## 4. 卡片上长什么样

- 标题：`<项目名> · DSH`，项目名取 `cwd` 最后一段；没有 `cwd` 就显示 `DSH`。
- 正文：`summary`，没有就按 §2 的规则从 `toolInput` 里挑。
- 按钮：`允许` / `拒绝`（可填一句理由）/ `总是允许`（仅当发了 `suggestions`）/ `去终端`。
- 快捷键：`Ctrl+Alt+Y` 允许、`Ctrl+Alt+N` 拒绝、`Ctrl+Alt+T` 去终端。卡片出现后 500 ms 内不响应，防误触。

## 5. 可选：`/dsh/activity`

如果 DSH 能在「用户自己处理完了」的时候发个事件，卡片能立刻收掉，不用等超时：

```
POST /dsh/activity
{ "sessionId": "ses_01J...", "settled": "turn" }
```

- `settled: "turn"` — 这一轮结束了，该会话所有等待中的请求都算结束。
- `settled: "toolCall"` + `toolName` + `toolInput` — 某一次调用有结果了，只结掉那一条。
- 岛仔立刻回 `{}`，不阻塞。这个接口**可不实现**，不实现只是卡片多挂一会儿。

## 6. 安全要求（硬性）

1. 只连 `127.0.0.1`，不要连 `0.0.0.0` 或局域网地址。
2. 不要读、不要打印 `token`；日志里出现就脱敏。
3. 不要在 `Origin` 头里塞东西。
4. 不要为了「连不上」而扫端口——端口从配置文件读，读不到就回落。
5. 请求体里不要放对话正文、环境变量、密钥、文件内容（只放路径）。
6. 插件不要在岛仔没响应时无限重试；最多重试一次且间隔 ≥ 3 秒。

## 7. 先自测（写插件之前）

岛仔跑着、`agent_approval` 开着的前提下：

**PowerShell**

```powershell
$cfg = Get-Content -Raw -Encoding UTF8 "$env:APPDATA\Daozai\agent-approval.json" | ConvertFrom-Json
$body = '{"apiVersion":1,"sessionId":"test-1","cwd":"D:\\work\\demo","toolName":"shell","toolInput":{"command":"npm test"}}'
$r = Invoke-WebRequest -Uri "http://127.0.0.1:$($cfg.port)/dsh/permission-request" `
     -Method Post -ContentType 'application/json' `
     -Headers @{ Authorization = "Bearer $($cfg.token)" } -Body $body -TimeoutSec 140
$r.Content
```

跑起来之后岛仔应弹出卡片；点「允许」→ 上面的命令打印 `{"decision":"allow"}`；点「去终端」→ 打印 `{"decision":"terminal"}`。

**curl**

```bash
TOK=$(python -c "import json,os;print(json.load(open(os.path.expandvars(r'%APPDATA%\\Daozai\\agent-approval.json')))['token'])")
curl -sS -X POST http://127.0.0.1:47833/dsh/permission-request \
  -H "Authorization: Bearer $TOK" -H "Content-Type: application/json" \
  -d '{"apiVersion":1,"sessionId":"t","toolName":"shell","toolInput":{"command":"ls"}}'
```

**验收要点**：卡片出现 → 四个按钮都能点 → 回答是 `decision` 那几个值之一 → 不点头等 120 秒收到 `terminal` → 关掉岛仔再请求，连接应快速失败（不是挂 2 秒以上）。

## 8. 我需要你告诉我的三件事

契约是两边的，这几件只有你知道：

1. **在哪个钩子点拿到「待审批」**：DSH 插件 API 里，工具执行前有没有可拦截的同步钩子？拿到的是什么结构（工具名、参数、会话 id 从哪来）？
2. **怎么提交决定**：DSH 接受 `allow once` / `allow always（会话级）` / `deny` 的 API 是什么？是返回值、事件、还是改状态？
3. **能否阻塞**：插件能不能在钩子里同步等最多 140 秒？如果 DSH 宿主对插件有超时限制（比如 5 秒），那这套「挂住等用户」的模式就不成立，得改成
   「插件只上报，岛仔的回答走另一个通道回灌 DSH」——那种情况告诉我宿主超时，我改协议。

第 3 点最关键，它决定架构。先回答这个，其余可以边写边对。

## 9. 岛仔侧的改动记录

- `src/agent_approval/decision.rs`：新增 `Agent::Dsh` 与 `/dsh/permission-request`、`/dsh/activity` 路由
- 请求体按本文 §2 解析（camelCase），响应按 §3 生成（中性 `decision`，不是 Claude Code 的 `hookSpecificOutput`）
- 卡片、队列、超时、快捷键、鉴权全部复用现有实现，没有第二套
