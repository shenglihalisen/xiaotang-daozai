# 手表键盘输入方案（REDMI Watch 6 Vela 快应用）

> 2026-12-26。调研依据：Vela 官方文档 <https://iot.mi.com/vela/quickapp/zh/components/form/input.html>、
> 本地 `D:\vela_docs\events.txt`、固件字符串（`vela_ap.bin`）。

## 0. 结论

**可行，而且不需要系统输入法。** 快应用的 `input` 组件只有 `button / checkbox / radio` 三种 type，没有文本输入框；
全固件也搜不到 IME / 拼音词库（`pinyin` 0 命中）。但是快应用的通用事件（`click` / `touchstart` / `touchmove` /
`touchend` / `longpress` / `swipe`）齐全，`div`+`text` 能任意排版，所以可以**自己画一个软键盘**（纯 UI 按钮 + JS 状态机）。
之前做的第 6 页「语音」在 RW6 上本来就用不了（`@system.record` 不支持），**原地改成键盘页**最顺。

## 1. 还能怎么输入（全部候选）

| 方式 | 可行性 | 说明 |
|---|---|---|
| 自绘软键盘 | ✅ | 本方案，主要路线 |
| 快捷短语 / 选项菜单 | ✅ | 用 `picker` 或几个大按钮：点「明天」→「下午三点」→「提醒我」→「开会」→ 发送。零打字 |
| 电脑/手机代打 | ✅ 最省事 | 岛仔已有局域网 47840 HTTP：加 `/w/keyboard`，电脑/手机网页打字 → 手表轮询显示。适合坐着用 |
| 语音 | ⚠️ | `@system.record` 没有；只能走 watch6-recorder 的 BIN 表盘录音 |
| 系统输入法 / 文本输入组件 | ❌ | 文档无此组件，固件无 IME |
| 蓝牙 HID 键盘 | ❌（快应用无 API） | 固件有 HID host 的串口调试命令（send_keyboard），但快应用没有暴露 |
| 传感器手势 | ❌ 不适合 | `system.sensor` 可读加速度，但做不出文字 |

## 2. 主方案：拼音全键盘（QWERTY）

### 2.1 版面（设计宽 390，物理 432×514，圆角 72 的安全区已留）

```
┌────────────────────────────────┐
│  mingtian xiawu sandian       │  ← 输入串（拼音），单行 + 光标
│  ①明天 ②明天见 ③明天…          │  ← 候选条（可选，见 2.4）
├────────────────────────────────┤
│  q w e r t y u i o p           │  第1行 10 键
│  a s d f g h j k l             │  第2行 9 键
│  ⇧ z x c v b n m ⌫            │  第3行 8 键
│  [123] [   空格   ] [  发送  ]  │  第4行 3 键
└────────────────────────────────┘
```

- 键尺寸：可用宽 ≈ 358（左右各 16）。第 1 行 10 键 → 34px/键，gap 2，高 46；第 2 行 9 键 → 38px；第 3 行 8 键 →
  42px（⇧、⌫ 稍宽 46）。第 4 行高 50。总高 46×3 + 50 + gap 6 ≈ 196。
- 字号 20，键背景 `#1c1f27`，按下高亮 `#f2a93b`（复用我们的配色）。按一下 `vibrator.vibrate({mode:'short'})`。
- 顶部输入串 3 行内 `text-overflow: ellipsis`；发送后清空，状态行显示反馈（「已发给岛仔」/「已发给 DSH」）。

### 2.2 交互 / 状态机（页面 JS）

```
kbText     拼音串（小写，用空格分词）
kbPage     'abc' | '123' | 'sym'
kbShift    大写
kbCandidates  []  ; kbCandidateActive
kbOut      已上屏的文字（候选字 + 英文）
```

| 操作 | 行为 |
|---|---|
| 点字母 | `kbText += ch`；请求候选（防抖 150ms） |
| 点空格 | 若 kbText 非空 → 按候选上屏第一候选；否则插空格 |
| 点候选 | 用该词替换 `kbText` 的整个拼音段，追加到 `kbOut` |
| ⇧ | 切换大小写（英文/数字用） |
| ⌫ | 删除 kbText 最后一字符；空时删 kbOut 末尾 |
| 123 | 切数字页（1-0、常用标点），再点「abc」切回 |
| 发送 | `POST /w/input {text: kbOut + kbText}` → 清空、显示已发送 |

### 2.3 中文怎么写出来（关键）

**A. 先做「直接发拼音」，零词库（推荐第一版）**
- 不发上去也可以：把 `mingtian xiawu sandian tixing wo kaihui` 原样发给岛仔 AI/DSH —— LLM 直接能读拼音。
  只需要 1 个 `POST /w/input` 路由 + 键盘 UI，无任何词典依赖。
- 测例：`mingtian xiawu sandian tixing wo kaihui` → 加待办「开会」15:00。

**B. 候选词（第二阶段）**
- 手表 JS 做拼音词典不现实（词库大、内存小）→ 由**电脑端**出候选：`POST /w/pinyin {q:"mingtian"}` →
  返回 `["明天","明天见",...]`（pypinyin/词频表，几十 KB 放 PC 端库里）。手表只显示候选条（每行 3 个，点选）。
- 整句拼音要走「分词 + 组句」：简化为逐段（按空格分段）候选，够用。
- 或者干脆全部交给 LLM：`POST /w/input` 的 text 是拼音，让 AI 猜（LLM 对拼音很准）。

### 2.4 版面数字核对

- 设计宽 390，去左右 padding 16×2 → 358。
- 第1行 10 键：10×34 + 9×2 = 358 ✔；第2行 9 键：9×38 + 8×2 = 358 ✔；
  第3行：⇧46 + 6×42 + ⌫46 + gap 7×2 = 358 ✔（z x c v b n m 共 7 个字母键用 42 不够算：46+7×36+46+16=360 微调）。
- 顶部区 ~80，候选条 ~34，键盘 ~196，状态行 ~24 → 334，剩 514−334−顶栏 54−底 padding 28 = 98 余量 ✔。

## 3. 备选：T9 九宫格（键大，适合单手）

```
 [1  .]  [2 abc] [3 def]
 [4 ghi] [5 jkl] [6 mno]
 [7 pqrs][8 tuv] [9 wxyz]
 [⌫] [0 空格] [发送]
```
- 3 列 × 4 行，每键 ~110×62，超大好按。
- 数字串要映射回拼音：需要 PC 端「拼音音节枚举」；或直接发数字让 LLM 猜（歧义大，不推荐）。
- 适合第二阶段+候选引擎做好后。

## 4. 备选：快捷短语键盘（零打字，1 小时可做）

- 3×4 大按钮：`今天` `明天` `上午` `下午` `点` `提醒我` `开会` `待办` `开始专注` `25分钟` `看日程` `找文件` …
- 点词 → 句子上屏 → 「发送」。不用键盘不用词库，**建议第一版同时做这个**（兜底）。
- 还能从 `voice_sessions` / todo 列表里动态生成最快的词。

## 5. 备选：电脑/手机代打（最快最省事）

- 岛仔已有 HTTP 服务（47840，HMAC），`/w/state` 手表 1 秒轮询一次。
- 加 `POST /w/input`（手表→电脑）与 `GET /w/input-pending`（手表轮询）；电脑上写个 `watch-input.html`（本地浏览器打开）打字 → 手表页显示 →「发送」。
- 躺着用手机浏览器也是同一个页面。零 UI 设计成本。
- 如果只是坐着用 DSH 已经能直接打，手机代打主要用于「躺着发指令给岛仔 AI」。

## 6. 与现有语音页/内嵌 AI 的关系

- 第 6 页「语音」在 RW6 上无 `@system.record` → 直接把它改成「键盘」页（5 个 swiper + 1 个键盘 = 仍是 6 页，页面数组不用动）。
- 发送目标沿用 `voice_sessions`（DSH 会话列表）或「岛仔 AI」。先接到 `docs/embedded-ai-plan.md` 的内嵌 AI：
  `POST /w/input {text}` → 内部当成「已识别的语音文字」推进 `voice_*` 状态机（`voice_result` 那条）→ `agent.followup` / MCP add_todo。
  也可以**直接复用 `voice_result`**：把 text 填进 voice 的这一段 `<id>` 就行——不改流程。
- 状态条沿用现有：`已发给 AI… / 已发送 / 失败：…`

## 7. 实施步骤（估）

| 步 | 内容 | 估时 |
|---|---|---|
| K1 | `index.ux` 第 6 页改「键盘」：字母 3 行 + 空格/⌫/发送；状态 `kbText`；点按 → 拼字符串 | 0.5 天 |
| K2 | `api.js` 加 `input(text)` → `POST /w/input`；`watch/mod.rs` 加路由（HMAC 同签名）→ 转 `voice_result` 同路径 / 或 `/w/voice-text` | 0.5 天 |
| K3 | 快捷短语键盘（另一页/同页 tab） | 0.2 天 |
| K4 | 候选词（PC 端 pinyin 词典） | 0.5 天 |
| K5 | 数字/符号页、长按退格连删 | 0.2 天 |

**先做 K1+K2（约 1 天）就能用**：29 键全键盘 + 直接发拼音 → 岛仔 AI 懂拼音 → 加待办 / 专注 / 找文件。

## 8. 风险 / 注意

- 34px 的键在 432 屏上最小点击面积 37px —— 建议 key 高度 46、间隙 2，按键时短震确认；先做 T9 或短语键盘兜底。
- Vela 模板循环 `for` 造键 vs 手写 29 个节点：快应用模板对循环支持有限（之前页面都是手写绑定），**手写 29 个 `<div class="k">` + 一个 `data-key`** 就行，别用动态生成。
- 不要用 `input type=button`（样式受系统主题影响）→ 用 `div`+`text`+`onclick`（前几页就是这么做）。
- 键盘页占满下半屏时要留 28px 底部安全边距（圆角屏）。
- 没做候选词时，用户要么直接发拼音（AI 能懂）、要么点短语。
- iPhone 上打字不必，这个只服务手表。

## 9. GitHub 现成方案（2026-12-26 搜）

### kllss/watchmate — 完全对口（REDMI Watch 6，MIT）
<https://github.com/kllss/watchmate>（72 KB，2026-10-26 建，0 star）：「REDMI Watch 6（Vela RPK）上的 AI 助手：**自绘中文键盘**、三种运行模式、零依赖桥接服务」。
就是把我上面设想的方案做出来了：

- `src/pages/Compose/index.ux`：QWERTY 三行（q-p / a-l / z-?）+ 4 个候选条 + **常用短语板**（4 页×12 句，分页）+ 123 符号页 +
  空格/⌫/发送（`send` 64×44）+ 清空；`designWidth: 432`；字数上限 220。
  键位：key 38×44（中排 42 宽）、fkey 58/46、候选 96×34、输入框 96 高 —— 跟我的草稿几乎一样。
- `src/core/ime.js + ime-data.js`：**不是完整输入法**，是「尾部拼音 → 词表前缀匹配」：`jt → 今天`、`jintian → 今天`
  也命中；词表约 270 条 `词|全拼|首字母`（pinyin-pro 校音）；`commit` 用候选替换尾部的拼音串；
  `candidates()` 4 个；没有声调/分词/长句联想。另有 4 页常用短语板（帮总结/翻译/待办清单/…）。
- `src/core/boot.js`：Vela 编译器坑 —— 本地 `.js` 模块**不能写 export**（`exports is not defined` 黑屏），
  改用副作用模块挂 `globalThis.__wm`；Vela 不渲染 emoji，图标用 PNG。
- 其余：Home/Ask/Settings 页、demo/direct/bridge 三模式（OpenAI 兼容直连或本地 Node 桥接 `bridge/server.mjs`）、build.mjs（调 aiot-toolkit）、
  `docs/真机验收清单.md`（未勾，看着是待验收）。MIT License。
- **可抄**：`ime.js`+`ime-data.js` 可以直接拿（MIT，注出处）；Compose 的键盘布局和键尺寸当参考；也可整个 fork。
  它的 `globalThis.__wm` 模块写法要避免 —— 我们现有页面用的是普通 `import` 的 CommonJS 风格，兼容。

### FDQWERT/xiaomi-band-dict — 小米手环 8 Pro（非 W6），可参考键位
<https://github.com/FDQWERT/xiaomi-band-dict>：手环 8 Pro 的离线词典快应用，自带 26 小写字母键盘（字母序 5 键一行 ×6 行，
键位 58×56，键盘区 scroll 200px，删除/清空固定底部）。两条经验：`div` 默认 flex-direction 是 row（竖排容器必须显式 column）；
把键做大（58×56）比密排 QWERTY 更适合手表。它不是 Watch 6 的包，不能直接装，只能借思路。

（搜索词：watch6 keyboard / redmi watch 6 keyboard / REDMI Watch 6 键盘 / vela 键盘 / watchmate … 只有 watchmate 对得上。）

## 10. 实现状态（2026-12-26）

已实现（0.1.15）：第 6 页由语音页改为键盘页（QWERTY 三行 + 4 候选条 + 123 符号页 + 4 页×12 常用短语 + 空格/⌫/发送/确认条）；

watch/src/common/ime.js + ime-data.js 取自 kllss/watchmate（MIT）；watch/src/common/api.js 加 input(text,target) → POST /w/input；src/watch/mod.rs 加 oice_input：把文字直接塞进同一 voice 状态机（confirm→sending→poll_voice_commit→voice_ack→sent）。

### 10.1 去掉语音后（2026-12-26）

小蛋糕要求去掉手表语音链路后，输入通道不再沿用 voice_* 命名：/w/input、/w/input-target、/w/state.input / input_sessions / input_target；插件方法 poll_input_commit / input_ack / input_sessions。watch/src/common/recorder.js 已删除，manifest 去掉 system.record / system.file；设置项 watch_voice_confirm 已删。手表 0.1.16。
