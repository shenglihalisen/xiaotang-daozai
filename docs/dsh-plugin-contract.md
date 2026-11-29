# DSH 插件 ↔ 岛仔 审批契约 v1

岛仔这一侧**已经实现完毕并跑在你机器上**。写 DSH 插件的人只需要读这一份，不需要问人。

---

## 0. 一句话

DSH 插件在**工具即将执行、等待用户批准**的那一刻问岛仔；岛仔弹卡片，用户点「允许/拒绝」，
插件拿到决定后交回 DSH。**任何异常都必须回落到 DSH 自己的审批弹窗**，绝不允许默认放行。

---

## 1. 先判断你的宿主是哪种（这一步决定架构）

在写代码前，先在 DSH 插件 API 里确认一件事：**你能不能在自己的钩子里同步等待最多 140 秒？**

| 你的情况 | 用哪套 | 说明 |
| --- | --- | --- |
| 钩子可以阻塞到用户回答 | **A 同步模式**（§3） | 最简单：一个 HTTP 请求，返回即决定 |
| 钩子必须立刻返回，但**允许「延后决定」**（插件先返回 pending，之后用宿主 API 提交结果） | **B 异步模式**（§4） | 两个请求：创建拿 id，轮询取结果 |
| 钩子必须立刻返回，且**不允许延后决定** | **C 只显示**（§6） | 只能上报「某会话在等审批」给岛仔显示，不能替用户决定。这种情况告诉岛仔那边的人，不需要写插件逻辑 |

判断方法：给钩子加一个 `sleep(5)`，看宿主会不会报错、超时或杀掉插件。
**能睡满 5 秒的，A 基本可用；宿主有硬超时的，用 B。**

如果 A 和 B 都做不到，就直接说「C」，别硬做——那套协议在岛仔侧不存在。

---

## 2. 通用约定（A、B 都一样）

### 2.1 端点与鉴权

```
POST http://127.0.0.1:47833/dsh/permission-request
Host: 127.0.0.1:47833
Authorization: Bearer <token>
Content-Type: application/json
（不要带 Origin 头）
```

**端口和令牌不要硬编码**，每次请求前读：

```
%APPDATA%\Daozai\agent-approval.json
{ "port": 47833, "token": "<64 位十六进制>" }
```

- 文件不存在 → 岛仔没装或没跑过 → 直接回落 DSH 原生审批。
- 端口会变（被占用时岛仔换端口并重写该文件）→ 建议缓存 30 秒或检测文件 mtime。
- 令牌变了说明岛仔重置过配置，重读即可，用户无感。

### 2.2 请求体

```json
{
  "apiVersion": 1,
  "mode": "sync",
  "sessionId": "ses_01J…",
  "cwd": "D:\\work\\demo",
  "toolName": "shell",
  "toolInput": { "command": "npm test" },
  "summary": "跑测试",
  "suggestions": ["shell:npm test:*"]
}
```

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `apiVersion` | 是 | 固定 `1`。别的值岛仔回 `400`，插件回落 |
| `mode` | 否 | `"sync"`（默认）或 `"async"` |
| `sessionId` | 是 | 岛仔按它排队：同一会话同时只显示一张卡片 |
| `toolName` | 是 | 工具名，原样显示 |
| `cwd` | 否 | 用来在卡片上显示项目名 |
| `toolInput` | 是 | 工具参数，**原样**传。岛仔只展示：优先 `command`/`cmd`，其次 `file_path`/`path`，再 `url`，都没有就显示截断 JSON |
| `summary` | 否 | 一句话摘要，给了就优先显示（比岛仔自己猜的准） |
| `suggestions` | 否 | 「总是允许」的规则，**格式由插件定义**，岛仔只判断「有没有」并原样回传 |

**不要发**：对话正文、环境变量、密钥、剪贴板内容、文件内容（只发路径）。

### 2.3 决定值

| `decision` | 插件必须做什么 |
| --- | --- |
| `allow` | 按「允许一次」继续执行 |
| `deny` | 按「拒绝」中止；`message` 可给模型看 |
| `allowAlways` | 用回传的 `suggestions` 建**本轮会话**规则，再执行。不要写进全局配置 |
| `terminal` | **在 DSH 自己的弹层里重新问**——这次岛上没参与 |

---

## 3. A 同步模式

请求体 `mode` 省略或 `"sync"`。岛仔会**挂住这个 HTTP 连接**等你：

```json
{ "decision": "allow" }
```

- 岛仔最多等 **120 秒**，超时回 `{"decision":"terminal"}`。
- 插件侧建议超时 **140 秒**（保证岛仔先放弃、插件后放弃，用户不会看到两边都卡着）。
- `allowAlways` 时带 `suggestions`（原样）；`deny` 时可能带 `message`。

### 用户在 DSH 里自己处理掉了

比如用户在你的终端里直接按了 Esc。岛仔**察觉不到**，那张卡片会挂到超时。
如果你知道这个事件，调一次 §5 的 `/dsh/activity` 把卡片收掉；不知道就等超时，功能不受影响。

---

## 4. B 异步模式

请求体加 `"mode": "async"`。岛仔**立刻**回答，卡片照常出现：

```json
{ "id": 42, "pending": true }
```

之后插件轮询取结果（每 1 秒一次，最多 140 秒）：

```
POST http://127.0.0.1:47833/dsh/permission-result
{ "id": 42 }
```

| 返回 | 含义 |
| --- | --- |
| `200 {"pending": true}` | 用户还没点，继续轮询 |
| `200 {"decision": "allow"}` | 有结果了，**取走即销账**，同一个 id 再问会 `404` |
| `404 {"error": "…"}` | id 不存在或已过期（岛仔只留 10 分钟） |

补充规则：

- 异步模式**不回传 `suggestions`**：插件本来就有自己那份，`allowAlways` 时直接用自己的。
- 卡片挂 **130 秒**没人点，岛仔会自动收起并按 `terminal` 记账。
- 轮询间隔 ≥ 500 ms，别打满；总轮询时间到 140 秒就放弃并回落。

### 只有 B 才需要考虑的坑

1. **别丢 id**：创建和轮询之间要能持久化（插件内存被打断时）。id 丢了就等于这次审批没人管，卡片会自己超时收起，DSH 那边你也就只能回落。
2. **同一个 `sessionId` 串行**：岛仔自己排队，但异步模式下你会同时拿到多个 id。建议插件也按 `sessionId` 串行提交，否则用户会看到卡片一张接一张。
3. **不要重复创建**：同一个工具调用只创建一次。

---

## 5. 可选：活动事件

知道「用户自己处理完了」时发这个，卡片能立刻收掉：

```
POST /dsh/activity
{ "sessionId": "ses_01J…", "settled": "turn" }
```

- `settled: "turn"` — 这一轮结束，该会话所有等待中的请求都算结束。
- `settled: "toolCall"` + `toolName` + `toolInput` — 某次调用有结果了，只结那一条。
- 立刻回 `{}`，不阻塞，不需要处理返回值。
- **可不实现**，不实现只是卡片多挂一会儿。

---

## 6. C 只显示（不能决定时）

如果宿主既不能阻塞、也不允许延后决定，就不要写审批逻辑。可以只发活动事件让岛仔知道
「这个会话在等审批」——但 v1 协议里没有「纯状态上报」接口，这种情况请直接告诉岛仔维护者，
需要另加一个 `POST /dsh/status`。**不要用审批接口假装上报**，那会让用户看到点不动的卡片。

---

## 7. 错误与回落（硬性）

| 情况 | 判定 |
| --- | --- |
| 连接失败 / 被拒 | 300 ms 内连不上就当岛仔没开 |
| `401` / `403` | 令牌不对或不是本机请求；**不重试**，回落 |
| `400` `404` `405` | 契约不匹配（版本/路径），回落 |
| `413` | 请求体超过 4 MiB，回落 |
| 响应不是 JSON / 缺 `decision` / 值不认识 | 回落 |
| 超时 | 回落 |

**回落 = 走 DSH 自己的审批流程。绝不允许把失败当成 `allow`。**
重试最多一次，间隔 ≥ 3 秒。

---

## 8. 卡片长什么样

- 标题：`<项目名> · DSH`（项目名取 `cwd` 最后一段；没有就只显示 `DSH`），蓝紫色圆点。
- 正文：`summary`，没有就按 §2.2 的规则挑。
- 按钮：`允许` / `拒绝`（可填一句理由）/ `总是允许`（仅当发了 `suggestions`）/ `去终端`。
- 快捷键：`Ctrl+Alt+Y` / `N` / `T`，卡片出现后 500 ms 内不响应（防误触）。

---

## 9. 安全要求（硬性）

1. 只连 `127.0.0.1`，不要 `0.0.0.0`、不要局域网地址。
2. 不要打印或上报 `token`；日志里出现要脱敏。
3. 不要在 `Origin` 头里塞东西（会被 403）。
4. 不要扫端口——端口从配置文件读。
5. 请求体里不放对话正文、环境变量、密钥。
6. 无条件放行的实现（比如「岛仔没开就放行」）是**不可接受**的。

---

## 10. 自测清单（写插件前后各跑一遍）

岛仔跑着、设置里 `AI 审批` 开着的前提下：

| # | 动作 | 期望 |
| --- | --- | --- |
| 1 | 错误令牌 POST | `401 {"error":"令牌缺失或不正确。"}` |
| 2 | `apiVersion: 2` | `400 {"error":"不支持的 apiVersion。"}` |
| 3 | 缺 `sessionId` | `400 {"error":"缺少 sessionId。"}` |
| 4 | 打 `/dsh/nope` | `404 {"error":"不认识的路径。"}` |
| 5 | 正确请求（sync） | 屏幕顶部弹卡片；点允许 → `{"decision":"allow"}`；点去终端 → `{"decision":"terminal"}` |
| 6 | 正确请求但不点 | 120 秒后收到 `{"decision":"terminal"}` |
| 7 | 关掉岛仔再请求 | 连接快速失败（不是挂 2 秒以上） |
| 8 | 关掉设置里的开关再请求 | 立刻 `{"decision":"terminal"}` |
| 9 | `mode:"async"` 创建 | 立刻 `{"id":N,"pending":true}` |
| 10 | 异步创建后立刻轮询 | `{"pending":true}` |
| 11 | 异步创建后点允许再轮询 | `{"decision":"allow"}`，再问同一个 id → `404` |
| 12 | `POST /dsh/activity {"settled":"turn"}` | `200 {}` |

现成命令（PowerShell）：

```powershell
$cfg = Get-Content -Raw -Encoding UTF8 "$env:APPDATA\Daozai\agent-approval.json" | ConvertFrom-Json
$h = @{ Authorization = "Bearer $($cfg.token)" }
$sync = '{"apiVersion":1,"sessionId":"t1","cwd":"D:\\work\\demo","toolName":"shell","toolInput":{"command":"npm test"}}'
(Invoke-WebRequest "http://127.0.0.1:$($cfg.port)/dsh/permission-request" -Method Post -ContentType 'application/json' -Headers $h -Body $sync -TimeoutSec 140).Content
```

---

## 11. 参考实现（JS 骨架，可直接改）

### 公共部分

```js
import fs from "node:fs";
import path from "node:path";

const CONFIG = path.join(process.env.APPDATA, "Daozai", "agent-approval.json");
const FALLBACK = Symbol("fallback");           // 回落 DSH 原生审批

function endpoint() {
  try {
    const cfg = JSON.parse(fs.readFileSync(CONFIG, "utf8"));
    if (!cfg.port || !cfg.token) return null;
    return { url: `http://127.0.0.1:${cfg.port}`, token: cfg.token };
  } catch {
    return null;                                  // 没装岛仔、读不到 → 回落
  }
}

async function post(ep, route, body, timeoutMs) {
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), timeoutMs);
  try {
    const res = await fetch(ep.url + route, {
      method: "POST",
      headers: { "Content-Type": "application/json", Authorization: `Bearer ${ep.token}` },
      body: JSON.stringify(body),
      signal: ctrl.signal,
    });
    if (!res.ok) return { error: `HTTP ${res.status}` };   // 401/403/400/404/405/413 都走这里
    return { json: await res.json() };
  } catch (err) {
    return { error: String(err) };                        // 连接失败、超时
  } finally {
    clearTimeout(timer);
  }
}
```

### A 同步

```js
export async function askDaozai({ sessionId, cwd, toolName, toolInput, summary, suggestions }) {
  const ep = endpoint();
  if (!ep) return FALLBACK;
  const r = await post(ep, "/dsh/permission-request", {
    apiVersion: 1, mode: "sync", sessionId, cwd, toolName, toolInput, summary, suggestions,
  }, 140_000);
  const d = r.json?.decision;
  if (!["allow", "deny", "allowAlways", "terminal"].includes(d)) return FALLBACK;
  if (d === "terminal") return FALLBACK;         // 交给 DSH 自己问
  return { decision: d, message: r.json.message, suggestions: r.json.suggestions };
}
```

### B 异步

```js
const POLL_MS = 1000, GIVE_UP_MS = 140_000;

export async function askDaozaiAsync({ sessionId, cwd, toolName, toolInput, summary }) {
  const ep = endpoint();
  if (!ep) return FALLBACK;
  const created = await post(ep, "/dsh/permission-request", {
    apiVersion: 1, mode: "async", sessionId, cwd, toolName, toolInput, summary,
  }, 5_000);                                      // 创建是立刻返回的，短超时就够
  const id = created.json?.id;
  if (!id) return FALLBACK;

  const deadline = Date.now() + GIVE_UP_MS;
  while (Date.now() < deadline) {
    await new Promise((ok) => setTimeout(ok, POLL_MS));
    const r = await post(ep, "/dsh/permission-result", { id }, 5_000);
    if (r.error) return FALLBACK;
    const d = r.json?.decision;
    if (!d) continue;                             // pending
    if (!["allow", "deny", "allowAlways", "terminal"].includes(d)) return FALLBACK;
    if (d === "terminal") return FALLBACK;
    return { decision: d, message: r.json.message };
  }
  return FALLBACK;
}
```

### 接进 DSH

```js
const verdict = await askDaozai(request);          // 或 askDaozaiAsync
if (verdict === FALLBACK) return host.askUser(request);   // 回落：走 DSH 自己的弹层
if (verdict.decision === "deny") return host.deny(verdict.message ?? "用户在岛仔里拒绝了");
if (verdict.decision === "allowAlways") host.allowForSession(verdict.suggestions);
return host.allowOnce();
```

---

## 12. 版本与变更

- v1：`/dsh/permission-request`（sync/async）、`/dsh/permission-result`、`/dsh/activity`。
- 岛仔侧实现在 `src/agent_approval/`（`decision.rs` 的 `parse_dsh` / `dsh_response` / `dsh_result`，
  `server.rs` 的异步账本 `AsyncState`）。上游 Fly Island 没有这套，是本仓库新增的。
- 协议改动会改 `apiVersion`。插件收到 `400 不支持的 apiVersion` 就回落，不要重试。
