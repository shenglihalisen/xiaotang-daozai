# watch6-recorder 调研 + 岛仔 AI 可做的事

> 调研日期：2026-12-26。仓库：<https://github.com/qianliji/watch6-recorder>（qianliji，Python/Lua/C/Java，MIT 仅覆盖有权授权的代码，厂商固件/SDK 不在内）。
> 当前版本：BIN 表盘 0.5.3 / Android App 0.5.1 / 连接组件 RPK 0.5.0。

## 一、项目是什么

**一句话**：给 REDMI Watch 6 补上「离线录音 + 手表回听 + 经小米运动健康无线导出到 Android 手机」。

- 不设云账号、不要 API Key；录音存在设备本地。
- 明确**不含**语音转写、翻译、电脑输入、网络上传（README 原话）。
- 手机 App 只用于接收 / 校验 / 回听 / 分享 / 保存到 Download。

### 它绕过了 `@system.record`

我们之前查 Vela 官方支持表：`@system.record` 在 REDMI Watch 6 上「不支持」。这个项目用的是**自己精确适配的录音表盘 BIN**（Lua 页面 + 原生采音/封存/播放 ABI），所以能录 —— 代价是**只认 REDMI Watch 6 / P65 / 3.100.043，且 AP/audio 镜像指纹必须吻合**，否则拒绝启动。

### 组成

| 组件 | 文件 | 作用 |
|---|---|---|
| 手表表盘 | `Watch6-Recorder-0.5.3.bin` | 录/暂停/续录/结束保存、完整回听、发起导出；用「表盘自定义工具」安装 |
| 手表连接组件 | `Watch6-Recorder-Identity-0.5.0.rpk` | 只提供通信身份（同包名同证书），不录音 |
| Android App | `Watch6-Recorder-Phone-0.5.1.apk` | 经小米运动健康（MiFitness SDK）接收、校验、播放、保存 Download、分享 |

### 数据流 / 格式

```
表盘 BIN 录音（离线）
  → /data/watch6recorder/ 分段封存（不碰 VoiceSpace 录音目录）
  → 结束保存后准备 WAV：单声道 PCM16，8000 或 16000 Hz
  → w6r1 协议（JSON over 小米运动健康 SDK 消息通道，每条 ≤4096 B）：
        recorder_offer / recorder_chunk(≤2048 B, CRC32) / recorder_finish
        phone → recorder_ack(durable, next)
        整条 CRC32 + archive_hash 校验，断点续传；最大 PCM 134,348,800 B
  → Android App 私有目录 files/recordings/<id>/recording.wav（+ checkpoint）
  → 用户在手机上：回听 / 系统分享 / 「保存 Download」→ Download/Watch6-YYYYMMDD-HHMMSS-<id8>.wav
```

- App 无网络权限；没有自动上传；没有转写；不会自动删手表原音。
- 手机要求：Android 12+，已用小米运动健康配对 Watch 6；要授权附近设备、通知、后台/自启动。
- 手机端验证：`MediaStore.Downloads` 写入 + fsync 后才算「完整保存」；已收齐但保存失败可在手机点「完成保存」。

### 风险 / 限制

- 开发者预览；字段反馈来自单台设备，长时间息屏、低空间、打断场景未全面验收。
- 仅原生适配 `REDMI Watch 6 / P65 / 3.100.043` + 指纹吻合；其他固件/机型拒绝启动，不能靠改版本号。
- 安装需自备「表盘自定义工具」；用了非官方原生 ABI，自担风险。
- 自行构建 APK 需要获授权的 `xms-wearable-1.4.jar`，源码包不含厂商固件/SDK/签名。

## 二、AI 可以干啥

### A. 录音到手之后（逐字稿与理解）

1. **听写**：WAV → 带时间戳的中文/英文逐字稿（本地 SenseVoice 或云端 ASR 均可）。
2. **摘要 / 纪要**：要点、决议、责任人、截止时间，输出 Markdown。
3. **语音指令 → 操作岛仔**：一句话 → 调 MCP 工具：
   - 「明天下午三点提醒我开会」→ `add_todo{text:"开会", remind_at:"2026-12-27 15:00"}`
   - 「开始 25 分钟专注」→ `focus_timer{action:"start", minutes:25}`
   - 「明天有什么安排」→ `list_calendar{date:"2026-12-27"}`
   - 「找一下 watch 的方案文档」→ `find_files{query:"watch"}`
4. **从此前录音里提待办**：识别「我周四前要把报价发出去」→ 建议/自动加提醒。
5. **找录音 / 问答**：「上次说预算的那段在哪」→ 搜转写文本 / 文件名，定位到录音与时间点。
6. **整理归档**：自动命名（日期+主题）、打标签、按项目归类、沉淀到 Markdown/知识库。
7. **翻译**：中英双语对照稿。
8. **统计**：时长、语速、说话占比等粗统计。
9. **接 DSH**：把纪要交给 DSH agent 继续干活（写邮件、写文档、开任务）。

### B. 数据在手机 → 电脑的桥（必须先解决）

现状：WAV 只在 Android App 私有目录 / 手动保存的 Download / 系统分享。三条路：

| 路线 | 做法 | 自动程度 | 改动 |
|---|---|---|---|
| A 手动同步 | 手机「保存 Download」→ 云盘/互传/数据线同步到电脑 → 岛仔读 `Download/Watch6-*.wav` | 半自动 | 无（只加电脑端监听/转写） |
| B 改 APK 自动上传（推荐） | fork 这个 MIT 项目，安卓 App 加 `INTERNET` + 「自动传到电脑」开关：保存完成后把 `recording.wav` POST 到岛仔局域网新端点（如 `/w/recording`，走现有 HMAC 或配对 token） | 全自动：表盘一保存 → 电脑出文字 | 安卓 App 小改 + 电脑接收端 |
| C 脚本拉取 | adb / run-as 拉私有目录（发布版不可 debuggable，不推荐） | — | — |

w6r1 协议和手机校验不用动：电脑端收的是已校验完成的 WAV。

### C. 我们自己的「岛仔手表语音」怎么办

- 之前的手表第 6 页走 `@system.record`，RW6 官方不支持 → 不可用。
- 现实路线：**RW6 上用 watch6-recorder 录音 → 路线 B 桥到电脑 → 岛仔 AI 处理**。
- 我们自己的语音页可保留给支持的设备，或在 RW6 上退役/改成「录音说明页」。

### D. 要新增的 MCP / 内部工具（供岛仔内嵌 AI 用）

- `list_recordings`、`transcribe_recording(path|latest)`、`search_transcripts(query)`
- 转写是秒级任务，MCP 现有 `CALL_TIMEOUT=2s`：做成异步（返回 job id 轮询）或在岛仔 AI 内直接调用不走 MCP 同步超时。
- 现有 `add_todo` / `list_calendar` / `focus_timer` 直接复用。

## 三、参考来源

- README / docs：<https://github.com/qianliji/watch6-recorder>
- `docs/FEATURES.md`、`docs/COMPATIBILITY.md`、`docs/WIRELESS_EXPORT_PROTOCOL.md`、`phone-app/WIRE.md`、`phone-app/README.md`
- 源码要点：`phone-app/src/com/watch6/recorder/ReceiverService.java`（`files/recordings`）、`ArchiveStore.java`（`recording.wav`）、`MainActivity.java`（保存 Download / 分享）、`AndroidManifest.xml`（无 INTERNET 权限）
