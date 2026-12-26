# 小爱（VAS）录音：固件里是什么，能不能挖出来用

> 2026-12-26。样本同前：`miwear.watch.p65_v3.100.043_full_662aa7db.bin` → `vela_ap.bin`。
> 与 [wechat-recording-reverse.md](./wechat-recording-reverse.md) 配套。

## 1. 小爱不是快应用，是固件里的原生系统 app

- 固件字符串里有：`[VAS] register voice_assistant app`、`com.xiaomi.miwear.voice`、`/resource/app/launcher/xiaoai.bin`、`aivs.appname`。
- `vela_resource.bin` 的 6 个预装 rpk 里**没有小爱**（只有 smarthome、ximalaya、baidu、bcz、netease、wechat）。
  → 小爱语音助手（VAS = Voice Assistant Service）是**直接编进 `vela_ap.bin` 原生代码**的系统 app，不是快应用。
- 入口：设置里的 `open_voice_assistant` 手势/`open_voice_assistant.setting`；`[VAS] voice_assistant page on create` 的页面是原生 LVGL 页面（资源 `/resource/app/voice/aivs/*.bin`）。
- 状态机：`Idle → Starting → Listening → Thinking → Presentation`（`[VAS] ---------->ChangeState [%s]->[%s]`）。
  回调：`replyASR` / `replyNLP` / `replyTTSText` / `replyTTSAudio` / `replyError` / `Listening Timeout` / `Thinking Timeout`。

## 2. 它的录音（Recorder）长什么样

`vela_ap.bin` 里 `[VAS]` 相关日志 214 条，其中有一组完整的录音器日志：

```
[VAS] Recorder::open
format=opusraw:sample_rate=16000:ch_layout=mono:b=32000:vbr=0:compression_level=1
[VAS] RECORDER_BEGIN STATUS = %d
[VAS] RECORDER_stop
[VAS] RECORDER_BEGIN_CLOSE = %d
[VAS] Recorder::close / Recorder::~Recorder / Recorder::Recorder
[VAS] Abnormal exit, need to actively close
voice/src/audio/recorder/ringbuffer/ringbuffer.c
```

- 格式 **opusraw**：16 kHz / 单声道 / 32 kbps / VBR 0 / compression_level 1 —— 不是 WAV。
- 数据进 `ringbuffer.c`（循环缓冲）→ 直接喂 VAS 的 ASR 通道，**不落盘、没有文件**。
- `RECORDER_BEGIN` / `RECORDER_BEGIN_CLOSE` 是系统音量键/媒体会话的录录音状态控制。

## 3. 能不能「挖出来用」

| 路子 | 结论 |
|---|---|
| 把它当快应用 API 调 | ❌ 没有。`vela_ap.bin` 的 35 个 `system.*` 快应用 feature 名单里**没有任何 voice/ai 相关项**（无 `system.voice`、无 `system.ai`）。快应用拿不到 VAS。 |
| 把 VAS 的 Recorder 代码「抠出来」装进自己的快应用 | ❌ VAS 是编进固件的原生 C 代码（`VASControl`、`VASControl Constructor/Destructor`、`aivs_*`、`vas_run` 等），不是 rpk，也没有可引用的 JS 边界；它跟 VAS 会话状态机、`aivs_transport`（蓝牙连手机的小爱服务）和 小爱云端 ASR/NLP/TTS 全链路绑死 —— 不是一个通用录音机。 |
| 抄它的参数自己录：`opusraw 16k mono 32kbps` | ✅ 思路对，但还是得**自己拿到采音 ABI**。watch6-recorder 的 `native/p65-media.c` 做的就是这件事（证明 P65 3.100.043 的 media 采音能调）。VAS 只是另一个「固件自己的原生 app 也在用同一套 media 采音」的旁证。 |
| 改 VAS 让它输出 WAV | ❌ 固件只读、签名固件无法重刷。 |

## 4. 结论

- 小爱的录音比微信还「封闭」：微信至少是个 rpk，能看到 JS 引用的 `WECHAT_APP` 原生库名；
  小爱是**纯原生固件 app**（`com.xiaomi.miwear.voice`，VAS），连 rpk 都没有，所有代码只在 `vela_ap.bin` 里。
- 它证明了「固件里有 `media_recorder_*` / 16k 采音的能力」（VAS 自己在用，opusraw 32kbps 走 ringbuffer），
  但这跟我们能不能调是两回事 —— 第三方快应用没有入口。
- 可走的路仍然只有一条：**watch6-recorder 的 BIN 表盘 + 精确适配的原生采音 ABI**。
- 附带情报：VAS 的录音参数可用作参考（16 kHz mono / opus 32 kbps）；`[VAS] aivs_setproperty`、`aivs_list`、`aivs_play_control`、`aivs_widget` 等是 VAS 内部调用名，不是公开接口。
