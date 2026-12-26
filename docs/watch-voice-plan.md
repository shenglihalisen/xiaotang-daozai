> ⚠️ **已废弃（2026-12-26）**：小蛋糕决定去掉「手表语音」整条链路（`/w/voice` 分块上传、WAV 处理、DSH SenseVoice 转写、`agent.followup` 语音提交、确认开关）。本文仅作历史存档，相关实现已从代码删除。手表文字输入改走键盘页的 `/w/input`，见 [watch-keyboard-plan.md](./watch-keyboard-plan.md)。

# 手表语音输入 → 电脑转文字 → 交给 AI 执行 · 技术方案

> 状态：草案 v3（2026-12-26），**用户已拍板**：
> ① 识别完**直接发给 AI**，确认做成开关（默认关）；
> ② **可以选择发到哪个 DSH 会话**；
> ③ 录音最长 **30 秒**；
> ④ 确认超时 **120 秒**；
> ⑤ 录音到 **20 秒起每秒震动一次**（短震，提醒快到 30 秒上限）。
>
> 依据（均为本机现有资料，不靠猜）：
> - `docs/watch-plan.md` —— 手表通道初版方案
> - `D:\vela_docs\` —— 交接包里的 Vela / AIoT 开发文档（`fetch.txt`、`events.txt`、`manifest.txt`、`bg.txt`）
> - `src/watch/mod.rs`、`watch/src/common/api.js` —— 现有通道实现
> - `docs/plugins/notice-provider-v1.md` —— DSH 插件与岛仔的 TCP 协议
> - DSH 安装目录里的 `dsh-experimental-speech-to-text`、`dsh-experimental-speech-to-text-sensevoice`、`dsh-experimental-voice-input-bundle`、`dsh-agent` 的 README / 类型定义

## 实现状态（2026-12-26）

**P0 结论（官方文档，2026-12-26）**：`@system.record` 的支持明细表里 **REDMI Watch 6 = 不支持**
（该表只有 Xiaomi Watch S5 支持）。所以「手表录音 → 电脑转写」在 RW6 上按官方文档走不通。
手表语音页仍保留：拿不到录音 API 时会显示「这台手表不支持录音」。
\watch/src/common/recorder.js\ 已按官方文档的真实签名重写：ecord.start({duration, sampleRate, numberOfChannels, encodeBitRate, format:'wav', success(data.uri), fail}) + ecord.stop() + ile.readArrayBuffer({uri, success(buffer)})（manifest 另加 system.file）。要真机确认是否真的没有，只能装 0.1.14 rpk 试。

**已接好的外围**：岛仔「本机通知来源」已授权 `daozai.deepseek-harness`（`%APPDATA%\Daozai\plugin-notices\sources.json`，凭据 `daozai.deepseek-harness.json` 已生成）；
DSH 桌面 profile 的 package.json 已加 `@daozai/deepseek-harness`（link 到 `~/.dsh/daozai-harness-adapter`）并加入 bundles；
**需要重开 DSH 客户端**才生效。

**端到端实测（2026-12-26 18:29，PC 侧）**：Windows TTS 生成 3.5 秒 16k 单声道 WAV → 签名 `POST /w/voice` 分两块上传
→ 插件 `poll_voice` → DSH SenseVoice 转写 → `confirm`（「明天下午3点提醒我开会。」）→ `POST /w/voice-commit(send=true)`
→ 插件 `agent.followup` → `voice_ack` → `sent`。全链路通过。岛仔入口已接受非规范 fmt 块（如 SAPI 的 18 字节）并规范成 44 字节 WAV 头。
真机录音仍未验证（RW6 官方支持表为不支持）。

已实现（尚未真机验证）：

- 岛仔：`/w/voice`（分块上传 + WAV 校验 + 临时文件）、`/w/voice-commit`、`/w/voice-target`；
  `/w/state` 新增 `voice` / `voice_sessions` / `voice_target` / `voice_confirm_required`。
- 插件协议：`voice_sessions` / `poll_voice` / `voice_result` / `poll_voice_commit` / `voice_ack`（notice-provider v1 扩展）。
- DSH 集成插件：400 ms 轮询转写（`ctx.get('speechToText')`）→ `agent.followup` 提交 → `voice_ack`；每 1.6 秒上报会话列表。
- 设置：手表通道页「语音发送前确认」（默认关）。
- 手表：第 6 页「语音」——会话选择（点按轮换）、按住说话（touchstart/touchend）、30 秒上限、20 秒起每秒短震、
  64 KiB 分块 base64 上传、确认开关开着时的文字 + 发送/取消、状态显示。
- 手表录音走 `watch/src/common/recorder.js`：`require('@system.record')`（manifest 已声明 `system.record`），
  拿不到就显示「这台手表不支持录音」——**真机录音 API 的入参/回调还没验证（P0）**。

## 0. 一句话

手表上**按住说话**（最长 30 秒），录音经现有手表通道传到电脑；电脑用 DSH 自带的**本地 SenseVoice**转成文字；
文字作为**一条用户消息**投进**手表选中的 DSH 会话**（默认是最近活跃的会话），AI 照常执行；
手表上显示「识别到的文字 / 已发送 / 失败」。若打开「发送前确认」开关，则先在手表显示文字，等按「发送」。

## 1. 目标 / 非目标

**目标**

- 手表上不用打字（Vela 没有文本输入框），直接对 AI 下指令。
- 录音最长 30 秒；全程不出局域网：录音不上云端，转写用本机模型。
- 复用现有手表通道的安全模型：47840 端口 + HMAC 签名 + 白名单路由 + 限流 + 审计。
- 手表上可以选目标 DSH 会话；不选就自动发给最近活跃的 root 会话。
- 电脑端把文本交给 DSH 的**真实用户消息**通路，不另开权限口子。

**非目标（先不做）**

- 语音回复 / TTS 读回来。
- 多轮语音对话、实时流式识别（DSH 语音服务目前也只支持整段录音转写）。
- 任意 shell 命令入口。

## 2. 现状与硬约束

### 2.1 现有手表通道（已实现）

- `src/watch/mod.rs`：TCP/HTTP 端口 **47840**，只绑局域网。
- 请求签名：`HMAC-SHA256(token, "POST\n" + 路径 + "\n" + 时间戳 + "\n" + nonce + "\n" + 正文文本)`，
  头 `X-Daozai-Ts` / `X-Daozai-Nonce` / `X-Daozai-Sig`；`@system.crypto` 不可用时退回 `Bearer`。
- 现有路由：`/w/ping`、`/w/find`、`/w/pair`、`/w/state`、`/w/decide`、`/w/answer`、`/w/media`、
  `/w/volume`、`/w/key`、`/w/copy`、`/w/todo`、`/w/report`。
- 限流：`state` 120 次/分/IP；动作类 20 次/分；`key` 240 次/分。
- `/w/state` 目前返回：`pending`（审批/提问）、`media`、`volume`、`foreground`、`code`、`todos`、`events`、`serverTime`。
- 手表是 Vela 快应用：432×514 方屏，5 页 swiper（审批/媒体/音量/翻页器/今天），**没有 input 文本框**（`D:\vela_docs\input.txt`）。
  触摸事件有 `touchstart` / `touchmove` / `touchend` / `longpress` / `click`（`D:\vela_docs\events.txt`）。

### 2.2 Vela 侧的关键未知（P0）

- `D:\vela_docs` 里**只有 `system.audio`（播放）**，没有任何录音接口；manifest 的 features/permissions 示例也没有录音。
- `fetch.fetch` 支持 `POST`，body 可以是 `String` / `Object` / `ArrayBuffer`，`responseType` 支持 `text/json/file/arraybuffer`（`fetch.txt`）。
- 文档里也**没看到文件读取 API**（只有 `@system.storage` 的键值存取）。录音 API 如果只给一个文件路径而读不回来，方案也要跟着变。
- ⇒ 必须先做 P0 探路：**Vela 到底能不能录音、录出来怎么拿到字节**。见 §9。

### 2.3 DSH 侧已经有的东西（读了安装包里的源码/README）

- 语音服务 `ctx.speechToText`（包 `dsh-experimental-speech-to-text`）：
  - `resolve({ audio: Uint8Array, language?, providerId? }) -> SpeechSpec`
  - `transcribe(spec, AbortSignal) -> { text, audioSeconds, inferenceSeconds }`
  - Provider `sensevoice-local`（`dsh-experimental-speech-to-text-sensevoice`）：本机 CPU 上的 SenseVoiceSmall ONNX + Silero VAD，
    通过 `sherpa-onnx-node` 跑；INT8 权重约 239 MB；**不需要 Python**。
  - 输入必须是**规范的 16 kHz 单声道 PCM16 WAV**：44 字节头，`RIFF/WAVE/fmt `，`audioFormat=1`、`channels=1`、
    `sampleRate=16000`、`byteRate=32000`、`blockAlign=2`、`bits=16`；`data` 长度 = 文件长 − 44，且为偶数。不满足直接拒绝。
  - 要用户在 DSH 的插件管理页启用「语音输入」Bundle，并「下载并准备」模型后才 ready。
- DSH Agent 接口（`dsh-agent`）：
  - `ctx.agents.list()` 返回 `Agent[]`，每个有 `.session`；
  - `agent.followup({ content: [{ type: 'text', text: '…' }], source: { kind: 'user' } })` —— 投递一条普通用户消息并唤醒驱动器。
- 我们的 DSH 集成插件 `integrations/deepseek-harness/`：通过 **notice-provider v1** 协议和岛仔说话——
  插件读凭据文件，TCP 连 `127.0.0.1:<port>`，一行 JSON 的请求/响应；
  单帧上限 **128 KiB**（`plugin_notice.rs::MAX_FRAME`、`transport.mjs::FRAME_LIMIT`）。
  现有 method：`status`、`notify`、`status_update`、`status_clear`、`complete`、`poll_decision`、`poll_open`、`ack_open`。

## 3. 总体架构

```
┌────────────── 手表 (Vela) ──────────────┐
│  第 6 页「语音」：按住说话（≤30 s）→ 停 → 上传
│  会话选择：显示 DSH 会话列表，点一个设为目标
│  （可选）确认开关开着时：显示识别文字 + 发送/取消
└───────────────┬─────────────────────────┘
                │  POST /w/voice（JSON+base64 分块，HMAC 同现有，带 target）
                ▼
┌────────────── 电脑 · 岛仔 (Rust) ───────────────────────────┐
│  src/watch/mod.rs                                           │
│   · /w/voice：验签、限流、拼块、校验 WAV、临时文件            │
│   · /w/voice-commit：确认/取消（确认开关开着时用）            │
│   · voice 队列（内存）+ /w/state 里加 voice / voice_sessions  │
│  src/plugin_notice.rs                                       │
│   · 新 method：voice_sessions / poll_voice / voice_result /  │
│                 poll_voice_commit / voice_ack               │
└───────────────┬─────────────────────────┘
                │  一行 JSON（≤128KiB，只传临时文件路径）
                ▼
┌────────────── DSH 插件（integrations/deepseek-harness）─────┐
│  上报 voice_sessions（会话列表）                            │
│  轮询 poll_voice → 读 WAV → ctx.speechToText.transcribe()   │
│  → voice_result(text)                                       │
│  → 轮到发送时 poll_voice_commit → agent.followup(用户消息)  │
│  → voice_ack(sent)                                          │
└───────────────┬─────────────────────────┘
                ▼
        DSH 目标会话（AI 开始操作/回答）
```

**为什么转写在 DSH 插件侧，而不是岛仔自己实现 ASR：**

1. DSH 已经装好 SenseVoice 本机模型 + VAD + 下载校验，启用了「语音输入」就能用；岛仔再写一遍是重复造。
2. 「电脑端转文字」这个要求天然由 DSH 的 Host CPU 进程负责，模型更新、语言设置都跟着 DSH 走。
3. 岛仔只负责「搬运音频 + 排队 + 回显状态」，Rust 侧不引入 ONNX / ffmpeg 依赖。
4. 若将来要换云端识别，只需换 DSH 的 speech provider，岛仔和手表都不用动。

## 4. 协议设计

### 4.1 手表 → 岛仔：`POST /w/voice`

沿用现有签名方式（正文就是 JSON 文本）。正文：

```json
{
  "id": "v-1797746000-k3f9",
  "format": "wav",
  "rate": 16000,
  "channels": 1,
  "bits": 16,
  "target": "ses_xxx",        // 可选；不传 = 自动（最近活跃 root 会话）
  "seq": 0,
  "total": 1,
  "data": "<base64，可拆成多块，每块 ≤ 64 KiB 原始音频>"
}
```

- `id`：手表生成，一次录音一个；重试沿用同一 id。
- `target`：DSH 会话 id（从 `/w/state.voice_sessions` 里选）；不传则自动选最近活跃的 root 会话。
- 时长上限 **30 秒**：16 kHz/16 bit/单声道 = 32 000 B/s → 最多 **960 000 B**；base64 约 1.28 MB。
  按 64 KiB 原始音频分块 → 最多 15 块。**大文件建议先短说**（10 秒约 4 块）。
- 成功响应：`{"ok":true,"id":"v-…","phase":"queued"}`。
- 错误码：`bad_audio`、`too_large`、`busy`（队列满，默认同时只留 1 个待处理 + 1 个处理中）、
  `voice_disabled`、`rate_limited`、`bad_target`（目标会话不存在）。

**签名**：与现有路由完全一致（`POST\n/w/voice\nts\nnonce\n<这段 JSON 文本>`）。
注意：正文超过约 100 KiB 时 `@system.fetch` 是否允许需要 P0 实测（见 §9），所以设计上默认分块。

### 4.2 手表 → 岛仔：`POST /w/voice-commit`

确认开关开着时用：

```json
{ "id": "v-1797746000-k3f9", "send": true }   // send=false 取消
```

- 只接受当前处于 `confirm` 阶段且 id 匹配的任务；重复提交幂等。
- 响应：`{"ok":true}`；不匹配回 `stale`。

### 4.3 `/w/state` 新增字段

```json
"voice": {
  "id": "v-1797746000-k3f9",
  "phase": "queued",      // queued | working | confirm | sending | sent | error
  "text": "",             // 识别出的文字（confirm 起有值）
  "error": null,          // 失败原因（机器可读），见 §4.6
  "at": 1797746000
},
"voice_sessions": [
  { "id": "ses_abc", "title": "查看 GitHub 上的 medraview 项目", "active": true },
  { "id": "ses_def", "title": "修 medreview 报告", "active": false }
],
"voice_target": "ses_abc"  // 手表上次选的（没选过就是 null）
```

没有语音任务时 `"voice": null`。`voice_sessions` 由 DSH 插件上报（§4.4），最多 20 条；
`voice_target` 由手表 `/w/voice-target` 记住（可选；也可只在手表本地存）。

### 4.4 岛仔 ↔ DSH 插件：notice-provider v1 扩展（新增 5 个 method）

| method | 字段 | 响应 / 行为 |
|---|---|---|
| `voice_sessions` | `sessions: [{id,title,active}]` | 插件周期性上报当前 DSH root 会话列表（最多 20，title 截 80 字节）；岛仔缓存并放进 `/w/state` |
| `poll_voice` | 无 | `{"ok":true,"voice": null}` 或 `{"ok":true,"voice":{"id":"v-…","path":"…\\voice\\pending\\v-….wav","seconds":8.2,"language":"zh","target":"ses_abc"}}` |
| `voice_result` | `id`、`text` 或 `error` | `{"ok":true}`；岛仔记下文字，若确认开关关 → 置 `sending` 等待提交，若开 → 置 `confirm` |
| `poll_voice_commit` | 无 | `{"ok":true,"commit": null}` 或 `{"ok":true,"commit":{"id":"v-…","text":"…","target":"ses_abc"}}`（只给已确认/免确认的任务） |
| `voice_ack` | `id`、`sent`、`error?` | `{"ok":true}`；`sent=true` → 岛仔置 `sent`；`sent=false` → `error=voice_send_failed` |

- 只有带正确 token 的已授权来源能调用（沿用现有鉴权）。
- 插件每 **400 ms** 调一次 `poll_voice` / `poll_voice_commit`；`voice_sessions` 跟着 1.5 s 现有循环上报（有变化才发）。
- 取走即从队列移除（同一任务只发一次）；插件处理超过 **60 s** 未回报 → 岛仔标 `error: voice_timeout` 并删文件。
- 文件放在 `%APPDATA%\Daozai\voice\pending\<id>.wav`，**只在本地**；成功/失败/超时后删除。
- 文本回传给岛仔，用于手表显示（`/w/state.voice.text`）与 `watch.log` 审计（只记长度，不记内容）。

### 4.5 DSH 插件侧流程

```
每 400ms:
  r = query({ method: 'poll_voice' })
  if r.voice:
     try:
       speech = ctx.get('speechToText')
       if !speech: throw 'voice_unsupported'
       wav = readFile(path)                       // 校验交给 DSH
       spec = speech.resolve({ audio: wav, language: 'zh' })
       { text } = await speech.transcribe(spec, signal)
       if !text.trim(): throw 'voice_empty'
       await query({ method: 'voice_result', id, text })   // 注意：这里还不提交给 AI
     catch e:
       await query({ method: 'voice_result', id, error: normalize(e) })

   c = query({ method: 'poll_voice_commit' })
   if c.commit:
     try:
       agent = findAgentById(c.commit.target) || pick_agent()
       if !agent: throw 'voice_no_session'
       agent.followup({ content: [{ type: 'text', text: c.commit.text }], source: { kind: 'user' } })
       await query({ method: 'voice_ack', id: c.commit.id, sent: true })
     catch e:
       await query({ method: 'voice_ack', id: c.commit.id, sent: false, error: normalize(e) })

每 1.5s:
  query({ method: 'voice_sessions', sessions: agents.list().filter(root).map(...) })
```

### 4.6 状态机

```
queued ──(插件 poll_voice 取走)──▶ working ──(voice_result.text)──┬─(确认开关关)──▶ sending ──(voice_ack sent)──▶ sent
                                                                     └─(确认开关开)──▶ confirm ──(手表 /w/voice-commit send=true)──▶ sending ──▶ sent
任意阶段：error（见下表）；confirm 超时（默认 120 s）→ error=voice_confirm_timeout
```

### 4.7 错误码（统一给手表看）

| error | 含义 | 手表文案 |
|---|---|---|
| `voice_unsupported` | DSH 没启用「语音输入」或没有 speechToText | 电脑未开启语音输入 |
| `voice_not_ready` | 模型没下载/没准备 | 电脑先下载语音模型 |
| `voice_empty` | 没识别出文字 | 没听清，再说一次 |
| `voice_no_session` | 选中的会话/可用的 DSH 会话不存在 | 会话不在，重新选一个 |
| `voice_send_failed` | followup 抛错 | 发送失败 |
| `voice_timeout` | 60 s 内没结果 | 电脑没响应 |
| `voice_confirm_timeout` | 确认超时 | 确认超时 |
| `bad_audio` / `too_large` / `bad_target` | 录音格式/大小/目标不对 | 录音失败 |

### 4.8 目标会话怎么选

- 手表语音页点「会话」→ 显示 `/w/state.voice_sessions` 的列表（标题 + 活跃标记）→ 点一下设 `voice_target`，本地存一份（host 变了就清空）。
- 发送 `/w/voice` 带 `target`。
- 插件按 `target` 找会话；找不到（已关闭/已删除）→ `voice_no_session`，不自动改发别的会话。
- 没选过/`target` 为空 → 自动：正在运行的 root 会话里最近活跃的那个；再不行用最近有活动的 root 会话；都没有 → `voice_no_session`（不自动开新会话）。

### 4.9 「先确认再发送」开关

- 岛仔设置页加一项：**手表语音 → 发送前确认**（默认**关**）。
- 关：转写完直接进 `sending` → 插件提交给 AI。
- 开：转写完进 `confirm`；手表显示识别文字 + 「发送」「取消」；等 `/w/voice-commit`。
- 开关状态随 `/w/state.voice_confirm_required`（bool）给手表，用来决定显示哪个界面。

## 5. 手表端设计

- **入口**：`swiper` 新增第 6 页「语音」；大按钮「按住说话」。
  - `touchstart` 开始录音，`touchend` 停止并上传（`events.txt` 确认支持下）。
  - 时长上限 **30 s**，到点自动停；界面显示秒数。
  - **20 s 震动提醒**：录音到 20 秒时开始，**每秒短震一次**直到停止（20→30 秒共约 10 次）。
    用 `@system.vibrator`（`D:\vela_docs\vibrator.txt`）：`vibrator.start({ duration: 80, interval: 1000, count: 10 })`
    一次排好最省事；停止录音时 `vibrator.stop(id)` 取消。`manifest.json` 的 `features` 加 `system.vibrator`。
  - 录完先本地做 WAV 头（若录音 API 给的是裸 PCM/其它格式，见 §8）。
- **页面元素**（从上到下）：
  1. 顶部：目标会话按钮「发给：<会话标题>」（点开选列表）
  2. 中间：大按钮「按住说话」/ 录音中计时（0–30 s）/ 上传进度（第 n/m 块）
  3. 状态行：识别中… / 「识别到：<文字>」/ 已发送 / 失败原因
  4. 确认开关开时：文字下方「发送」「取消」两个按钮
  5. 最近 3 条识别记录（只存在内存，退出清空）
- **上传**：纯 JS 实现 base64 编码（Vela 没有 `btoa`）；按 **64 KiB 原始音频**分块 POST；
  失败重试 2 次（同一 `id`）；整次上传超时 60 s。
- **轮询**：停留在语音页时 1 s 调一次 `/w/state`，看 `voice.phase` / `voice_sessions`。
- **兼容**：老的 rpk 不认识 `/w/voice` 也能继续用（只是没有这一页）。
- **权限**：按 P0 结论在 `watch/src/manifest.json` 里加对应的 feature / permission。

## 6. 电脑端（岛仔）改动

### 6.1 文件

| 文件 | 改什么 |
|---|---|
| `src/watch/mod.rs` | 新路由 `/w/voice`、`/w/voice-commit`、`/w/voice-target`；按 id 拼块；校验 WAV 头；写临时文件；`voice` / `voice_sessions` / `voice_target` 进 `/w/state`；限流（语音建议 6 次/分/IP）+ 审计 |
| `src/plugin_notice.rs` | 新 method：`voice_sessions` / `poll_voice` / `voice_result` / `poll_voice_commit` / `voice_ack`；VoiceQueue（Mutex）与超时清理 |
| `src/model.rs` + `src/extras.rs` | 设置项「发送前确认」（默认关）+ 测试 |
| `integrations/deepseek-harness/index.mjs` | 轮询 `poll_voice` / `poll_voice_commit`；`voice_sessions` 上报；调 `ctx.get('speechToText')`；`agent.followup` 提交；回 `voice_result` / `voice_ack` |
| `watch/src/common/api.js` | `voiceBlob(id, seq, total, target, base64)`、`voiceCommit(id, send)`、`voiceTarget(id)` |
| `watch/src/pages/main/index.ux` | 第 6 页 UI、录音、上传、会话选择、确认界面、状态显示 |

### 6.2 存储限制

- 同时最多 1 个进行中 + 1 个排队（`busy` 拒绝第三个）。
- 临时目录 `%APPDATA%\Daozai\voice\`：启动时清空 `pending/`（上次遗留）。
- 队列项 5 分钟无人取走 → `voice_timeout` 并删除。

## 7. 安全与隐私

- 音频上传走现有 47840 局域网端口 + HMAC 签名；未配对拿不到 token；限流防灌。
- 临时 WAV 只在本机 `%APPDATA%\Daozai\voice\`，完成后删除；不写日志内容。
- `watch.log` 只记：时间、voice id、时长、字节数、结果分类（成功/失败码）。
- `speechToText` 是本地 CPU 模型，**音频不出电脑**（除非以后换云端 provider）。
- **语音文本只是一条普通用户消息**：工具调用仍走现有审批流程，语音不会绕过审批。
- 目标会话必须由插件在 `agents.list()` 里确认存在，不接受任意会话 id 注入。

## 8. 降级与备选

| 情况 | 处理 |
|---|---|
| Vela 没有录音 API | 本方案作废。备选：手表只做「预设短语」按钮（不自由说话）；不是同一件事，需要重新确认 |
| 录音 API 只能给 AMR/AAC 等非 WAV | 电脑端转码到 16k 单声道 PCM16 WAV（需要内置转码或 ffmpeg；先看 P0 输出格式） |
| 上传大包失败/太慢 | 分块 64 KiB（本方案已含）；30 s 的 WAV 是 960 KB，最长录音上传可能很慢（P0 实测吞吐后定，见 §9） |
| DSH「语音输入」未启用 | `voice_unsupported`；DSH 插件管理页里启用 Bundle 并准备模型即可 |
| DSH speech 服务不可用/抛错 | `voice_result` 带归一化错误，手表显示对应文案，不重试无限次 |

## 9. P0 验证清单（先做，半天）

| # | 验证 | 怎么验 | 结论影响 |
|---|---|---|---|
| 1 | Vela 能不能录音 | AIoT IDE 文档搜录音 / 实机跑一个只调用录音 API 的探路 rpk | 没有就终止 |
| 2 | 录音输出怎么拿到字节 | API 返回文件路径还是数据？有没有文件读取 API？ | 决定要不要改走 `ArrayBuffer` 上传 |
| 3 | 录音格式/采样率可指定吗 | 能否直接 16 kHz / 16 bit / mono WAV | 不能就让电脑转码 |
| 4 | 上传吞吐 | 一次上传 64 KiB 与 960 KiB 各耗时多少、是否成功 | 决定分块大小和 30 s 是否现实 |
| 5 | DSH speechToText 现状 | 本机 DSH 是否已启用「语音输入」Bundle、模型是否 ready；插件里 `ctx.get('speechToText')` 是否拿到；转写一段 16k WAV | 决定是否先在电脑端开启/下载模型 |
| 6 | `agent.followup` 生效 | 插件向指定 root 会话投一条文本，看 AI 是否开始行动 | 不通就改走其他 DSH 入口 |
| 7 | 端到端延迟 | 录音 5 s → 手表看到「已发送」的耗时 | 决定轮询频率/提示文案 |

## 10. 里程碑

| 阶段 | 内容 | 判据 |
|---|---|---|
| M0 | P0 七项验证（探路 rpk） | 每项有结论 |
| M1 | 岛仔 `/w/voice` + `/w/voice-commit` + 临时文件 + 队列 + `/w/state.voice` + 单测/curl | 用 curl 传一段 WAV 能看到 `voice` 状态按状态机流转 |
| M2 | DSH 插件 `voice_sessions` / `poll_voice` → speechToText → `voice_result` → `poll_voice_commit` → `agent.followup` → `voice_ack` | 电脑上一条假语音能生成消息并让指定会话的 AI 行动 |
| M3 | 手表第 6 页 UI + 录音 + 分块上传 + 会话选择 + 确认界面 | 真机录一段，AI 收到文字 |
| M4 | 真机联调、时长/分块/超时调参 | 5–10 秒语音全链路 < 5 秒 |

粗估：M1 ~1 天，M2 ~1 天，M3 ~1.5 天，M4 ~0.5 天；M0 决定要不要继续。

## 11. 已确认（2026-12-26）

1. 识别完**直接发给 AI**；「先确认再发送」做成电脑端设置开关，默认关。
2. 手表上**可以选择发到哪个 DSH 会话**；不选 = 最近活跃 root 会话。
3. 录音最长 **30 秒**。
4. 「先确认再发送」的确认超时 = **120 秒**。
5. 录音到 **20 秒**起 **每秒震动一次**（短震）直到停止。

## 12. 待确认（细项）

1. 20 秒后的短震时长用 80 ms、间隔 1000 ms 可以吗（`vibrator.start` 的 duration/interval）。
2. 30 秒到点自动停止时要不要再长震一次。
