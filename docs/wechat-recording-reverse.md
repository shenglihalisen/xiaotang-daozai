# REDMI Watch 6 固件里的微信录音：怎么录的，我们能不能用

> 2026-12-26。样本：`miwear.watch.p65_v3.100.043_full_662aa7db.bin`
> （SHA-256 `662AA7DB5DD7EC98C4B7DA0F7BEC3066478FF45563C57B4CF3F16A2558CBC987`，120 MB，zip → ota.sh + vela_ap/audio/resource/sensor/ota）

## 1. 固件长什么样

- 顶层是普通 zip：`ota.sh`、`vela_ap.bin`（11.8 MB）、`vela_audio.bin`（2.9 MB）、`vela_resource.bin`（218 MB）、`vela_sensor.bin`、`vela_ota.bin`。
- `vela_resource.bin` 是 ROMFS 镜像，里面装着 6 个预装快应用 rpk（各自是一个 PK zip，有 EOCD 可切出来）：
  `com.xiaomi.smarthome.watch.1.0.3`、`com.ximalaya.wearsmart.7.4.0`、`com.baidu.BaiduMap.3.3`、
  `com.bcz.watch.1.0.11`、`com.netease.vela.1.0.45`、**`com.tencent.wechatrtos.release.1.1.0.rpk`**。
- 微信 rpk：1.13 MB，201 个条目（大量 emoji 图片）；`manifest.json` `versionName 1.1.0 / versionCode 2`，设计宽 390。
- 微信快应用 `manifest.json` 的 `features` 只有：`system.router`、`system.prompt`、`system.brightness`、`system.app`、
  `system.device`、`system.configuration`、`system.storage` —— **没有 `system.record`，也没有 `system.audio`**。

## 2. 微信的录音不是 `@system.record`，是它自己的原生库

### 2.1 快应用层

`pages/message/index.js` 里按着说话（长按）的链路：

```
TouchType.Start  → changeRecordState(1) → 长按 → changeRecordState(2) → postRecordAction(2) → this.startRecord()
startRecord():  每秒 timer 计 timeSec；timeSec>=60 → stopRecord(2)（send）
                每 3 秒 recordNoop()（防休眠/保活）
  → o.default.startRecord(conversation_name, cb)          （MessageModel，模块 7057）
```

`MessageModel`（模块 7057）的 4 个方法只是往一个 `adam` 桥上发命令：

```js
startRecord(e,t){ return this.adam.invokeFunction("startRecord", e, (e,s)=>{t(e)}) }
recordNoop(){ this.adam.callFunction("recordNoop", {}) }
stopRecord(e,t){ return this.adam.invokeFunction("stopRecord", e, t) }
```

`adam` = `this.$app.$def.adam` → 它在 `pages/message/index.js` 里不是 `@system.*`，而是：

```js
this.wechat = n.default.loadLibrary("WECHAT_APP")
this.wechat.js_regist_task_callback(...)
this.wechat.js_regist_event_callback(...)
this.wechat.js_invoke_function({ task_id, func_name, request_body })
```

也就是 **`@app-module/system.app` 的 `loadLibrary("WECHAT_APP")` 拿到一个厂家内建的原生库**，再走
`js_invoke_function(func_name, request_body)` 的通用 IPC 发 `startRecord` / `stopRecord` / `recordNoop`。
错误码枚举在模块 7057：`StartRecordError { RepeatStart:1, TimeOut:3, LostFocus:4, Channel:5, Logic:6 }`，
`StopRecordError { Success:0, NotRecording:2, Channel:5, Logic:6 }`；`stopRecord` 的 mode：`send` / `trans` / `cancel`。

### 2.2 原生层（在 `vela_ap.bin` 里）

字符串表里有：

```
/data1/wechat-rtos-service/watch/watch-service/src/watch_audio_manager.cpp
WatchAudioManager ... startRecord ... stopRecord ... recordNoop ...
kAudioRecordIdle / kAudioRecording   "Is recording and it is 60s timeout need auto stop"
"send voice" "trans voice" "cancel send voice"  "wrong notify silk data ..."
"sendvoicemsg wechat sdk error:%d"   "adam channel error:%d"
"notifyRecordState" ... "conversation_name" "voice_id" "SendVoiceMessage" "silk state:%d, data size:%d"
```

即：**微信 RTOS 服务**（`wechat-rtos-service/watch/watch-service`）里有一个 `WatchAudioManager` 负责开麦录音，
录到的是 **WeChat Silk** 语音消息（`silk begin state` / `encodePcmData` / `decodeSilkFile`），
通过 `SendVoiceMessage` 发给微信。还看到 `jsbridge_comm/adam_js_native_bridge.cpp` 里的一串函数名
（`getFile`、`cancelGetFile`、`waitChannelReady`、`startPlayAudio`、`stopPlayAudio`、`foregroundChanged`、
`getWatchVersion`、`getPhysicallinkState`、`getAdamchannelState`、`encodePcmData`、`decodeSilkFile`、`getDeviceLicense`、
`startLongpolling`、`getBindQRcode`、`getBindState`、`unbindWechat`、`cancelLogin` …）——就是 `adam` 那座桥。

## 3. 其他 rpk 的证据：没人用 `system.record`

我把 6 个预装 rpk 的 manifest 全解了：没有**任何一个**声明 `system.record`。
（喜马拉雅/网易云/百词斩/百度地图都只声明 `system.audio` —— 那是**播放**用的。）

`vela_ap.bin` 里确实有字符串 `system.record`，但只在字符串表里出现 1 次，旁边是 `system.audio`、`system.geolocation` 一组的
“feature 名字” 串池；而官方 `@system.record` 的 API 字段（`sampleRate`、`numberOfChannels`、`encodeBitRate`、
`onframerecorded`、`frameSize`）在 vela_ap/vela_audio 里**一处都搜不到** —— 说明这一版固件里 **`@system.record` 的
JS 实现根本没编进去**（与 Vela 文档“REDMI Watch 6 不支持”一致）。`record_start` 那个命中是系统自带的“录音测试”
页面（`mic_test` / `record_sign.check_tool`），不是快应用 API。

## 4. 结论：我们能不能照抄

| 路 | 可行性 |
|---|---|
| 用 `@system.record` | ❌ 固件里没有实现（文档也说不支持）。装了也拿不到。 |
| 学微信：`loadLibrary("WECHAT_APP")` + `js_invoke_function("startRecord", …)` | ❌ 那是微信自带的原生库（wechat-rtos-service），不是系统 API；别人的 rpk 里没有这个库名可加载。`loadLibrary` 是 system.app 的通用入口，但拿到的只有自己进程内/系统注册的库，微信那个名字是微信服务里注册的。 |
| 自己写表盘 BIN 直接调原生采音 ABI | ✅ 是 watch6-recorder 的路线（精确适配 P65 3.100.043 的 AP/audio 指纹），也是唯一能绕开 `@system.record` 缺口的路线。 |

**一句话**：REDMI Watch 6 的微信能录音，是因为微信自带了一个原生录音服务（`WECHAT_APP` 的 `startRecord` →
`WatchAudioManager` → Silk 编码 → 微信语音消息），和快应用的 `@system.record` 无关；这个能力没开放给第三方快应用。
所以我们的手表语音还是只能走 **watch6-recorder 的 BIN 表盘**（或等固件升级把 `system.record` 实现补上）。

## 5. 顺手得到的情报

- 微信 rpk 页面：`pages/entry|main|message|login|setting|pay|voip|main/channel`；有 `pages/voip`（通话）、`pages/pay`（微信支付）。
- `message/index.js` 有 `transferredRecordText` / `onTransferredRecordTextClick` —— 微信的语音转文字把识别结果 `s.text` 显示在按钮上（推测是手机端转写后回传文字），不是手表本地转写。
- `recordNoop` 每 3 秒调一次，60 秒硬上限，`StopRecordError.Success` 才拿到 `s.text`。
- 固件里 `vela_ap.bin` 还带 `system.folme`、`system.mqttmessage`、`system.interconnect` 等 35 个 `system.*` 名字。

## 6. 「能不能把微信的偷过来用」——逐条评估

结论：**不能直接拿**。微信录音 = 微信 rpk 的 JS + `loadLibrary("WECHAT_APP")` 背后的
`wechat-rtos-service`（adam-rpc）原生服务，两者都绑在 `com.tencent.wechatrtos` 这个包上。

| 想法 | 为什么不行 / 能到哪一步 |
|---|---|
| 复制微信 rpk 的 JS，改包名装我们自己的 | 微信 JS 调 `loadLibrary("WECHAT_APP")`（`@app-module/system.app` 的 `loadLibrary`）。这个库名在 vela_ap 的字符串表里只出现 1 次（`WECHAT_APP` / `BAIDU_MAP` 并列，像是给系统 App 的扩展库入口）。微信 rpk 的 manifest **没声明任何 wechat 相关 feature**，`loadLibrary` 是否对第三方包放行没有证据；就算放行，`WECHAT_APP` 背后是 `wechat-rtos-service`（`adam-rpc`）的进程，它要 `com.tencent.wechatrtos` 包 + 微信登录态 + 微信服务器才干活。 |
| 只抄「录音 API」 | 微信的录音 API 就是 adam rpc 的 `startRecord`/`stopRecord`/`recordNoop`，是微信自己服务私有的函数名，不是公开的 `@system.*`。别家的 rpk 里没有。 |
| 用 `system.app.loadLibrary("WECHAT_APP")` 直接调 | 没文档、没样例；`wechat feature is not defined` 这条报错说明它带 feature 门禁。而且录出来的格式是 WeChat **Silk**，还要 `decodeSilkFile` 才有 PCM——这些全在微信服务里。 |
| 改微信 rpk 签名重打包（同证书冒名） | 签不了：rpk 是微信证书签的，重签就成另一个 app（去不到微信的授权、也连不上微信服务）；这属于篡改已签名应用，且没有源码。 |
| **抄思路：自己写一个 BIN 表盘直调原生采音 ABI** | ✅ 唯一真能走的路：watch6-recorder 干的正是这个（`native/p65-media.c` `p65-media` 的采音 ABI + `profile.json` 里的 P65 3.100.043 指纹）。我们只能做同款。 |

附：`vela_ap.bin` 里 `wechat-rtos-service` 的路径串有 18 处（`/data1/wechat-rtos-service/adam-rpc/comm/*.cpp`、
`/data1/wechat-rtos-service/watch/watch-service/src/watch_audio_manager.cpp` 等）→ 它跟系统 AP 一起编进固件，
但**由微信 rpk 启动**（`wechat not be installed` / `wechat.appname`）——不是给第三方快应用用的公共 API。