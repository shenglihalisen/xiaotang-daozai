# 方案：手机网页遥控台 + 小米互联集成 + 会议倒计时 + 音频输出切换

> 状态：**方案（未开工）**。四项一起评审，确认口径后再动代码。
> 涉及：`src/watch/mod.rs`、`watch/`（新增 web 端）、`src/audio_out.rs`（新）、`src/calendar*`、`src/app.rs`、`src/extras.rs`。

## 〇、总览

| # | 项目 | 类型 | 预估 | 依赖 | 风险 |
|---|---|---|---|---|---|
| 1 | 手机网页遥控台 | 新功能 | 2 天 | 手表通道（已就绪） | 中：静态资源嵌入 |
| 2 | 小米互联集成 | 集成 | 1.5 天 | HyperConnect（已装 2.0.4.577） | **高：无公开 API** |
| 5 | 会议前倒计时 + 一键入会 | 新功能 | 0.5 天 | `mail::Item.links` + `calendar` | 低 |
| 10 | 音频输出一键切换 | 新功能 | 1 天 | `music_volume` 已有 COM 基础设施 | 中：设备热插拔 |

建议顺序：**5 → 10 → 1 → 2**。前两个独立、风险低、能立刻用；1 需要新增前端资产；2 不确定性最大，放最后探。

---

## 一、手机网页遥控台

### 1.1 目标

手机浏览器打开 `http://<电脑IP>:47840/`，输一次配对码，就能：

- 看当前审批并允许/拒绝
- 看媒体与音量，调音量
- 翻页（←→↑↓）
- 看待办并勾选、看日程
- 收/发剪贴板（见 1.6）

### 1.2 为什么能复用

手表通道已经把最难的部分做完了：

| 能力 | 现状 |
|---|---|
| 配对码换令牌 | `/w/pair`，60 秒窗口 |
| HMAC-SHA256 签名 | `X-Daozai-Sig/Ts/Nonce`，防重放 |
| Host / Origin 校验 | 挡 DNS rebinding |
| 限流 | 按 IP + 按路由 |
| 全部业务路由 | `/w/state` `/w/decide` `/w/answer` `/w/media` `/w/volume` `/w/key` `/w/todo` `/w/copy` |

**网页端只需要实现一个 JS 客户端**，协议完全不变。

### 1.3 关键差异：浏览器有 CORS

手表是原生 HTTP 客户端，浏览器不是。现在 `handle()` **一律拒绝带 `Origin` 的请求**（挡 CSRF），网页会被自己的防护挡掉。

方案：给网页开一条**受控的例外通道**。

```
浏览器请求：Origin: http://192.168.5.200:47840
```

放行条件（三者必须同时成立）：

1. `Origin` 的 host 部分必须是**本机 IP / localhost / daozai.local**（`host_is_local` 复用）
2. `Origin` 的 port 必须是 `47840`
3. scheme 必须是 `http`（我们没上 TLS）

满足就返回 CORS 头：

```
Access-Control-Allow-Origin: <原样回显 Origin>
Access-Control-Allow-Headers: Content-Type, X-Daozai-Sig, X-Daozai-Ts, X-Daozai-Nonce
Access-Control-Allow-Methods: POST, OPTIONS
Access-Control-Max-Age: 600
Vary: Origin
```

**不支持通配 `*`**——回显具体的 Origin，避免任意站点读到响应。

同时补 `OPTIONS /w/*` 预检路由（返回 204 + 上面那组头）。

> 这条改动的安全性分析：恶意站点 `evil.example` 的 Origin 是 `https://evil.example`，host 部分不是本机 IP，第 1 条就过不去。DNS rebinding 攻击者控制的是域名，Origin 里也是域名，同样过不去。所以「放行同源浏览器」不会削弱现有防护。

### 1.4 静态资源怎么发

Vela 那边是打包成 rpk；网页这边要嵌进 exe。三种做法：

| 做法 | 优点 | 缺点 |
|---|---|---|
| **A. `include_str!` 内嵌** | 零运行时依赖，单文件分发 | 改页面要重新编译 |
| B. 从磁盘读 `web/` 目录 | 改完刷新即生效 | 用户可能删掉/找不到 |
| C. 运行时下载 | 可远程更新 | 违背「本地优先」，且要签名校验 |

**选 A**。三个文件，总共预计 < 40 KB：

```
src/watch/web/index.html    结构
src/watch/web/app.js        逻辑（含 HMAC，用 SubtleCrypto）
src/watch/web/app.css       样式
```

`include_str!` 编译进二进制，`/` `/app.js` `/app.css` 三条路由直接返回。这样也不破坏「没有外网依赖」的原则。

### 1.5 页面结构

单页，三段式（手机竖屏）：

```
┌────────────────────────┐
│ 岛仔 · 小蛋糕      ●在线 │  ← 顶栏：电脑名 + 连接状态
├────────────────────────┤
│ 有待审批                │
│ 运行命令                 │
│ rm -rf build            │  ← 等宽命令块
│ [拒绝]      [允许]       │  ← 大按钮，拇指够得着
├────────────────────────┤
│ 待办 3          日程 2   │
│ ○ 写周报 18:00          │
│ ○ 交房租                │
├────────────────────────┤
│ 音量 ▁▂▃▄▅ 62%          │  ← 拖动条
│ ⏮ ⏯ ⏭   ← ↑ ↓ →        │  ← 媒体 + 翻页
└────────────────────────┘
```

**关键交互**：

- 3 秒轮询 `/w/state`（和手表一致）
- 允许按钮**两段式**：点一次变「确认允许？」，3 秒内再点才生效（防误触，和手表一致）
- 审批到达时 `navigator.vibrate(50)` + 标题闪烁
- 全部用原生 DOM，不引框架（体积 + 加载速度）

### 1.6 跨设备剪贴板（顺带）

既然网页端已经在，加两条路由：

| 路由 | 方向 |
|---|---|
| `POST /w/clip/put {text}` | 手机 → 电脑剪贴板 |
| `GET /w/clip/get`（其实用 POST） | 电脑剪贴板 → 手机 |

- 长度上限 8 KB（与 `MAX_BODY` 一致）
- 电脑侧只保留**最近 5 条**历史，5 分钟过期
- 剪贴板内容含密码管理器标记（`ExcludeClipboardContentFromMonitorProcessing`）时**拒绝上传**——避免把密码同步到手机

### 1.7 测试

| 测试 | 断言 |
|---|---|
| `cors_preflight_from_local_origin_is_allowed` | `Origin: http://192.168.5.200:47840` → 204 + 三个 CORS 头 |
| `cors_from_foreign_origin_is_still_rejected` | `Origin: https://evil.example` → 403，无 CORS 头 |
| `cors_origin_port_must_match` | `Origin: http://192.168.5.200:8080` → 403 |
| `static_assets_are_served` | `/` 返回 HTML，`/app.js` 返回 JS，`Content-Type` 正确 |
| `clip_round_trip` | put 后 App 侧能取到同样内容 |
| `clip_rejects_oversize` | 超过 8 KB → 413 |

### 1.8 验收

手机（同 Wi-Fi）打开 `http://192.168.5.200:47840/`：

1. 输配对码 → 进主界面
2. 电脑上触发一个审批 → 手机 3 秒内出现，点允许 → 电脑侧生效
3. 拖音量条 → 电脑音量跟着变
4. 点 ← → → PDF 翻页

---

## 二、小米互联集成

### 2.1 先说实话：它没有公开 API

我把装好的 `HyperConnect 2.0.4.577` 拆开看了：

| 位置 | 内容 |
|---|---|
| `C:\Program Files\MI\HyperConnect\2.0.4.577\` | Electron 主程序 `hyperConnect.exe`（204 MB）+ `resources/app.asar`（92 MB） |
| `resources/native-interconnect/win32/` | 原生层：`dist_clipboard.dll`、`MiDropTransfer.dll`、`MiSmartShareDLL.dll`、`micont_service.exe`、`micontinuity_sdk.dll` |
| 注册的 URL 协议 | `miclaw://`、`hyperConnect://`（都指向 `hyperConnect.exe "%1"`） |
| 命名管道 | `\\.\pipe\miclaw-interconnect-b51157365b5277e66955f1de08fa7532`（**带哈希后缀，每次安装都变**） |
| 本地监听 | `127.0.0.1:63407`、`127.0.0.1:55636`（Electron 内部用） |

**没有任何命令行接口、没有文档、没有稳定的 IPC 契约。**

### 2.2 asar 里能挖到的能力清单

`app.asar` 里有一份 native skill 注册表（给内部 AI 用的），其中「互传」组是：

| skill | 参数 | 说明 |
|---|---|---|
| `sendFileTransfer` | `[deviceId, [filePath...]]` | 直接发文件到指定设备 |
| `listFileTransferDevices` | `[]` | 实时设备列表 |
| `getFileTransferStatus` | `[]` | 传输任务状态 |
| `cancelFileTransfer` | `[{operationId}]` | 取消 |
| `respondToTransfer` | `[{operationId, accept}]` | 接收方接受/拒绝 |
| `sendFileListConfirmed` | `[{fileList, totalCount}]` | 右键菜单确认后发送 |

传输本身走的是**小米自己的局域网协议**（`MiDropTransfer.dll` + `libsodium` 加密 + 扫码/同账号握手），不是 HTTP。

### 2.3 三条可行路线

| 路线 | 做法 | 可行性 | 维护性 |
|---|---|---|---|
| **A. 唤起 deep link** | 调 `miclaw://transfer` 打开它自己的传输窗口，用户在小米 UI 里选设备 | **高**（协议已注册，实测能拉起） | 好（不碰内部实现） |
| **B. 塞文件给它** | 用 `miclaw://transfer?paths=...` 直接带文件进去（**参数名未知，需实测**） | 中 | 中 |
| **C. 直连 native skill** | 逆向 Electron 的 `ipcRenderer.invoke` 通道，或直接 P/Invoke `MiDropTransfer.dll` | 低（管道名带哈希、无导出文档、升级即坏） | **差** |

### 2.4 建议：只做 A，B 作为增强

**A 的实现（半小时）**：

```rust
// src/mi_connect.rs
/// 调起小米互联的传输窗口。返回是否成功唤起。
pub fn open_transfer() -> bool {
    std::process::Command::new("cmd")
        .args(["/c", "start", "", "miclaw://transfer"])
        .spawn()
        .is_ok()
}

/// 小米互联装没装。
pub fn installed() -> bool {
    std::path::Path::new(r"C:\Program Files\MI\HyperConnect").exists()
        || std::path::Path::new(r"C:\Program Files (x86)\MI\HyperConnect").exists()
}
```

岛上挂一个入口：**置物架页 → 「发送到手机」** → 弹系统文件选择器 → 选完唤起 `miclaw://transfer`。

但这里有个体验问题：**唤起后文件不会自动进去**，用户还得在小米窗口里再选一次。

**B 的探索（1 小时实测）**：

试这几种参数形态，看哪种能把路径带进去：

```
miclaw://transfer?paths=<urlencoded>
miclaw://transfer?filePaths=<json>
miclaw://transfer?path=<urlencoded>
```

如果都不行，就退回 A + 明确文案：「已打开小米互联，请在窗口里选择文件」。

### 2.5 明确不做

- **不逆向 `MiDropTransfer.dll`**。理由：管道名带安装哈希、协议无文档、`libsodium` 加密、升级必坏。投入产出比不成立。
- **不劫持它的剪贴板**。小米的剪贴板同步已经在跑（`dist_clipboard.dll`），我们再加一份会打架——两边同时写 Windows 剪贴板，谁后写谁赢，用户会看到内容乱跳。
- **不复刻它的传输协议**。那是私有协议 + 加密握手，复刻等于重写一个 MiDrop。

### 2.6 与网页遥控台的关系

两者**不重叠**：

| 场景 | 用哪个 |
|---|---|
| 手机 ↔ 电脑传文件 | 小米互联（已经很好用） |
| 手机控制电脑（审批/音量/翻页） | 网页遥控台 |
| 手机 ↔ 电脑传一段文字 | 网页遥控台的剪贴板（小米的剪贴板同步需要同账号 + 蓝牙范围） |

所以第 1 项和第 2 项是互补的，不冲突。

### 2.7 测试

| 测试 | 断言 |
|---|---|
| `installed_detects_hyperconnect` | 目录存在时返回 true |
| `open_transfer_is_a_no_op_when_missing` | 没装时返回 false，不 panic |

（真正唤起不做自动化测试——会弹窗打断。）

---

## 三、会议前倒计时 + 一键入会

### 3.1 现状

已经有的：

- `mail::Meeting`：`title / start / end / at / all_day / uid`
- `mail::Item.links`：邮件正文里提取的链接
- `local_calendar::Entry { event, reminder }`：本地日程 + 提醒分钟数
- `calendar.events`：未来 24 小时

**没有的**：会前主动倒计时、一键入会。

### 3.2 交互

会前 N 分钟（默认 5，可设 1/5/10/15），岛上出现一条：

```
┌──────────────────────────────────┐
│ ● 产品评审   4:32 后开始          │
│   10:00–11:00 · 3 人              │
│              [入会]  [稍后]       │
└──────────────────────────────────┘
```

- 倒计时每秒刷新
- 到 0 时变成「**已开始**」，标题转绿
- 「入会」→ 打开会议链接
- 「稍后」→ 3 分钟后重新提醒一次（只一次）
- 会议结束后自动消失

### 3.3 会议链接从哪来

按优先级：

1. `Item.links` 里匹配 `zoom.us/j/` `teams.microsoft.com/l/meetup-join` `meeting.tencent.com` `voovmeeting.com` `feishu.cn/j/`
2. `Meeting` 的 `.ics` 里 `X-GOOGLE-CONFERENCE` / `DESCRIPTION` 里的 URL
3. 都没有 → 按钮变「打开日程」，跳到日历页

### 3.4 数据流

```
calendar.events（已有，24 小时窗口）
  → 每秒筛出 start - now ∈ (0, N 分钟]
  → 挑最近的一个显示
```

不需要新线程，`App::frame()` 里算就行（已经在算 `current_hour` 之类）。

### 3.5 提醒去重

`local_calendar::Entry.reminder` 已经有这个字段，但那是**本地日程**用的。邮件来的会议没有这个字段。

方案：`App` 加一个 `meeting_prompted: HashSet<String>`（key = `uid`），提醒过就记下，进程重启后清空——会议提醒本来就是一次性的，不需要持久化。

### 3.6 测试

| 测试 | 断言 |
|---|---|
| `countdown_appears_within_the_window` | start = now + 4 分钟，窗口 5 分钟 → 显示 |
| `countdown_hidden_outside_the_window` | start = now + 30 分钟 → 不显示 |
| `countdown_shows_started_after_zero` | start = now - 1 分钟且未结束 → 「已开始」 |
| `join_link_picks_the_meeting_provider` | zoom / teams / 腾讯 / 飞书 各一条链接 → 各取对的 |
| `snooze_prompts_again_once` | 点稍后 → 3 分钟后再现；再点稍后 → 不再现 |
| `ended_meeting_disappears` | end < now → 不显示 |

### 3.7 风险

- **误报**：全天事件不该弹倒计时（`all_day == true` 跳过）
- **时区**：`Meeting.start` 是 Unix 秒，按本地时区解释——已有代码是这么做的，沿用
- **多个会议同时**：只显示最近的一个，其余进「还有 N 个」

---

## 四、音频输出一键切换

### 4.1 现状

`music_volume.rs` 里已经有：

```rust
IMMDeviceEnumerator
  → EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
  → device.Activate::<IAudioSessionManager2>
```

也就是说**枚举播放设备的代码已经存在**，只是用在「找音乐应用的音量会话」上。切换默认设备需要补三个 COM 接口：

- `IPolicyConfig`（未文档化，但广泛使用）或 Windows 10+ 的 `IAudioPolicyConfigFactory`
- `IMMDeviceEnumerator.GetDevice(id)` 取目标设备
- `SetDefaultEndpoint(deviceId, eConsole/eMultimedia/eCommunications)`

### 4.2 交互

岛上的音量条旁边加一个小按钮（或长按音量条），弹出设备列表：

```
┌──────────────────────────┐
│ 扬声器 (Realtek)      ✓   │
│ 耳机 (Realtek HD)         │
│ Redmi Buds 5 Pro          │
│ 小度智能屏                 │
└──────────────────────────┘
```

点一下立刻切，当前设备打勾。

### 4.3 实现要点

**接口选择**：

| 接口 | 可用性 | 选择 |
|---|---|---|
| `IPolicyConfig`（vista+） | 未文档化但稳定，Win7–Win11 都能用 | **用这个** |
| `IAudioPolicyConfigFactory` | Win10 1803+，需要 `Windows.UI.Core` | 备选 |

`IPolicyConfig` 的 CLSID 是 `{870af99c-171d-4f9e-af0d-e63df40c2bc9}`，IID `{f8679f50-850a-41cf-9c72-430f290290c8}`。需要手写 vtable：

```rust
#[repr(C)]
struct IPolicyConfigVtbl {
    // IUnknown 3 个
    query_interface: ...,
    add_ref: ...,
    release: ...,
    get_mix_format: ...,
    get_device_format: ...,
    set_device_format: ...,
    get_device_period: ...,
    set_device_period: ...,
    // 关键这个
    set_default_endpoint: unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> HRESULT,
    ...
}
```

**注意**：只需要 `SetDefaultEndpoint` 一个方法，但 vtable 前面 8 个方法必须占位，否则偏移错。

**设备列表缓存**：`EnumAudioEndpoints` 每次调用约 10–30 ms，不能每帧调。缓存 2 秒，或监听 `IMMNotificationClient`（设备插拔事件）——后者更好但要多实现一个 COM 回调接口。**先做 2 秒缓存**。

**热插拔**：拔掉耳机后列表要更新。2 秒缓存自然能覆盖。

### 4.4 权限

`SetDefaultEndpoint` 需要普通用户权限即可，不需要管理员。这是好消息——不用 UAC。

### 4.5 测试

| 测试 | 断言 |
|---|---|
| `device_list_is_cached` | 2 秒内连续调两次，只枚举一次 |
| `set_default_rejects_unknown_id` | 传不存在的 id → 返回 false，不崩 |
| `friendly_name_falls_back_to_description` | `PKEY_Device_FriendlyName` 取不到时用 `PKEY_DeviceInterface_FriendlyName` |

真机测试只能手动（会真的切设备）。

### 4.6 风险

- **`IPolicyConfig` 是未文档化接口**，微软不保证。但它是目前唯一稳定的方案，所有音量切换工具（SoundSwitch、AudioSwitch）都用它。
- **某些虚拟设备切过去会没声音**（比如 NVIDIA HDMI 没接显示器）。列表里显示设备类型图标，让用户能分辨。
- **通信设备（eCommunications）单独一套**。默认只切 `eConsole` + `eMultimedia`，不动 `eCommunications`——否则开会时会出问题。

---

## 五、排期与验收

| 阶段 | 内容 | 产出 |
|---|---|---|
| **P5** | 会议倒计时 + 一键入会 | 桌面版 + 6 条测试 |
| **P6** | 音频输出切换 | 桌面版 + 3 条测试 |
| **P7** | 手机网页遥控台 | 内嵌页面 + CORS + 6 条测试 |
| **P8** | 小米互联 deep link | 入口 + 2 条测试 |

每阶段：改 → 全量测试 → 预览/真机验证 → 提交。

### 总验收清单

- [ ] 会前 5 分钟岛上出现倒计时，点击能打开 Zoom/腾讯会议
- [ ] 音量条旁边能切设备，切完系统真的换输出
- [ ] 手机浏览器能配对、能审批、能调音量、能翻页
- [ ] 置物架「发送到手机」能唤起小米互联
- [ ] 全部现有测试仍绿

---

## 六、需要你决定的三件事

1. **网页遥控台的剪贴板**：要不要做？做的话多 1 条路由 + 密码管理器检测，约半天。
2. **小米互联**：接受「只唤起、不自动带文件」这个体验吗？如果能接受，A 路线半小时就能上。
3. **音频切换**：要不要把「通信设备」也一起切？默认我不动它，因为开会时会出问题。
