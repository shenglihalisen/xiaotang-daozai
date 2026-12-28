# 岛仔 daozai · Agent 工作交接（2026-12-28 23:11 Asia/Shanghai）

> **新 Agent 先读完本文件，再读 `AGENTS.md`。** 本文件记录本轮会话（2026-12-26 ~ 2026-12-28）结束时的真实状态、踩过的坑、未完成事项和必须遵守的用户规则。里面不含任何密钥；凭据只说明位置，不要复制到仓库/聊天/日志。

---

## 0. 一句话现状

- 用户：**小蛋糕**（中文，称呼助手「小家伙」）；要长期接手的是**岛仔（daozai）Windows 桌面工作台**，仓库 `shenglihalisen/xiaotang-daozai`（private fork，`origin`）。
- 本轮主线：把工作台里的「AI 助手」做成 **DSH 同款界面 + 独立 DSH 内核**（不共享主 DSH 的 sessionController）。
- 当前最终状态：**原生 egui 的 DSH 风格 UI** + **独立 `daozai-sdk` stdio JSON-RPC 内核**（`src/dsh_sdk.rs`），已端到端 smoke 通过。
- 当前功能代码最后提交：`09f52fd`，正好带 tag **`v0.6.80-yg.15`**；本 `HANDOFF.md` 是它之后的纯文档提交（`git log -1` 会显示文档 commit；`git describe --tags --abbrev=0` 仍是 `v0.6.80-yg.15`）。git 工作区干净，已 push origin/main。
- 最新 Release：`v0.6.80-yg.15`（id `499802186`）——**exe + watch rpk 两资产齐全**：
  `https://github.com/shenglihalisen/xiaotang-daozai/releases/tag/v0.6.80-yg.15`
- 部署：`D:\tools\daozai-dev\daozai.exe`，与 release 构建 exe SHA256 一致：
  `BD1648BF6232712A6523A34C397021231B98F1993D955EF7F8EBA243DE99CEC2`
- 实际仓库工作目录：`D:\workbuddyprojets\2026-11-28-22-04-31\daozai`
  （⚠️ 默认 shell cwd 是 `C:\Users\小蛋糕\Documents\deepseek-harness\default-workspace`，不是仓库；命令里一定写绝对路径或先 `Push-Location`。`AGENTS.md` 里写的 `D:\A-TangHao\...` 是旧工作树说明，本机当前实际用上面的路径，别被带偏。）

---

## 1. 用户规则（长期有效，必须遵守）

1. **简体中文**回复；用户叫小蛋糕。
2. **不要埋头干**：每完成一小点就用普通文字说一声，然后**立刻继续下一步**，不要等用户发话。
3. **全部做完才结束这一轮对话**（不要半成品当最终答复）。
4. **每次改动完成后**：本地 `git commit` + push 到 GitHub。
   - 推 GitHub 后的汇报固定格式：`<真实短哈希>:代码已经提交，<简短更新说明>`。
   - 新仓库默认 **private**；插件单独仓库，不和主程序混。
5. **每次改动都要传 GitHub Releases**（2026-12-27 小蛋糕明确；commit+push 之外还要 tag + Release + 资产）。注意：纯文档提交历史上没单独发版；新 Agent 若改了二进制/行为，必须按此规则发版。
6. 用户验收语言：觉得难看/不好会直说（「太难看了」「直接抄过来」）；已明确否定过的方案不要擅自换回去。
7. **UI 改动必须用仓库真实渲染核对**：`office_ui_tests.rs` 的 `shot(h, name, clock)`，通过环境变量 `DAOZAI_OFFICE_PREVIEW_DIR` 导出 PNG（1520×912 2x）。不要只画 Pillow 设计稿。
8. `AGENTS.md` 里的分支/工作树规则：小修复走 `main`，大功能走 `feat/…` 合 `test/acceptance`；但本轮所有改动都直接提交在 `main`（用户要求尽快看到）。新 Agent 继续前读 `AGENTS.md` 并和用户确认是否要开分支。
9. 不要泄露凭据（下面第 3 节说明敏感文件位置）。

---

## 2. 构建 / 测试 / 发布环境（本机）

### 2.1 Rust 工具链（Windows GNU target）

```powershell
$r='D:\workbuddyprojets\2026-11-28-22-04-31\daozai'
$env:PATH="D:\tools\llvm-mingw-20261117-ucrt-x86_64\bin;$env:USERPROFILE\.cargo\bin;$env:PATH"
$env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER="D:\tools\llvm-mingw-20261117-ucrt-x86_64\bin\x86_64-w64-mingw32-gcc.exe"
$env:CC_x86_64_pc_windows_gnu="D:\tools\llvm-mingw-20261117-ucrt-x86_64\bin\x86_64-w64-mingw32-gcc.exe"
Set-Location $r
```

- 目标：`x86_64-pc-windows-gnu`；工具链：`+stable-x86_64-pc-windows-gnu`。
- `cargo check`（快）：
  `cargo +stable-x86_64-pc-windows-gnu check --target x86_64-pc-windows-gnu --features record --lib`
- release 构建（约 5~7 分钟）：
```powershell
cargo +stable-x86_64-pc-windows-gnu build --target x86_64-pc-windows-gnu --release --features sdk-js --bin daozai `
  --config profile.release.lto=false --config profile.release.codegen-units=16 `
  --config profile.release.strip=true --config profile.release.opt-level=3
```
输出：`target\x86_64-pc-windows-gnu\release\daozai.exe`（约 47.7MB）。
- 全量单测（约 17 分钟，上次 2195 passed / 0 failed / 159 ignored / 1034.83s）：
  `cargo +stable-x86_64-pc-windows-gnu test --target x86_64-pc-windows-gnu --features record --lib -- --test-threads=1`
- 定向：
  - `... --lib -- --test-threads=1 ai_native`（11 tests）
  - `... --lib -- --test-threads=1 plugin_notice`（15 tests）
  - `... --lib -- --test-threads=1 office_ui_tests::ai_tab_preview`（4 tests，生成真渲染图）
  - `... --lib -- --test-threads=1 --ignored dsh_sdk::tests::sdk_smoke --nocapture`（1 test，真实起独立内核 + 调 Magpie 网关，约 7~10 秒，可能受网络影响）
- 真渲染：设置 `$env:DAOZAI_OFFICE_PREVIEW_DIR="$r\docs\ui\real-render"` 后跑 `office_ui_tests::ai_tab_preview`，得到 `ai-tab-empty.png / ai-tab-native.png / ai-tab-long.png / ai-tab-typing.png / ai-tab-loading.png` 等（`docs/ui/real-render/` 里的这些就是当前真实渲染）。其中空态=白底一条输入框；native=深色对话页。
- 注意：全量 2195 passed 是在 `eeea0bb`（修复前）上跑的；之后做了审计修复 `87e0ea7` 与清理 `09f52fd`，只重跑了定向（cargo check、sdk_smoke、ai_tab_preview、ai_native、plugin_notice）都过。**新 Agent 若改代码，建议再跑一次全量。**

### 2.2 部署

```powershell
# 1) 结束旧进程，复制，重试循环（DSH 会重启 --mcp 进程，文件可能短暂占用）
Get-Process daozai -ErrorAction SilentlyContinue | Stop-Process -Force
Copy-Item "$r\target\x86_64-pc-windows-gnu\release\daozai.exe" 'D:\tools\daozai-dev\daozai.exe' -Force
Start-Process 'D:\tools\daozai-dev\daozai.exe'
```
- 本机实际运行的是 `D:\tools\daozai-dev\daozai.exe`（不是 `target` 里直接运行）。
- 部署后核对 SHA256 一致。最近看到 4 个 daozai 进程（4752/15596/29452 是 01:26 启动的，34692 是 21:39 启动的），这是正常的多进程（含 `--mcp` 子进程/重启遗留）；以 `Get-Process daozai` 现查为准。
- **不要求 WebView2Loader.dll 了**：WebView2 方案已撤，依赖已删。

### 2.3 Git / GitHub / Release / 代理（重要坑）

- `gh auth token` 能拿到 token；**不要把 token 打印到输出/写文件/回复**。
- push 要走本地代理，可用：
```powershell
$tok=(& gh auth token 2>&1|Select-Object -First 1).Trim()
$b64=[Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes("x-access-token:$tok"))
git -c http.proxy=http://127.0.0.1:7890 -c http.schannelCheckRevoke=false `
    -c "http.https://github.com/.extraheader=AUTHORIZATION: basic $b64" push origin main
```
- 代理现状（2026-12-27 晚 ~ 28）：`http://127.0.0.1:7890` 通（偶发 000，重试）；`http://192.168.5.15:7890` 近期连不上。不要相信环境变量里的 `HTTP(S)_PROXY`；`curl` 显式 `-x http://127.0.0.1:7890 --ssl-no-revoke`。
- `gh` CLI 走代理会报 `x509: certificate signed by unknown authority`（TLS），**不要用 `gh release upload`**；用 `curl.exe --ssl-no-revoke -x http://127.0.0.1:7890 ...`。
- **大文件上传限速**：经代理实测约 92KB/s；不限制/大 max-time 会表现为 `http=100` 后挂起。用 `--limit-rate 100k --max-time 900`（yg.15 exe 47,764,480 B 用 477.6s 成功 201）。小 rpk 直接传。
- 创建 release API：
  `POST https://api.github.com/repos/shenglihalisen/xiaotang-daozai/releases`（body: tag_name/name/draft:false/prerelease:false/body）
- 上传资产：
  `POST https://uploads.github.com/repos/shenglihalisen/xiaotang-daozai/releases/<id>/assets?name=<name>`（`Content-Type: application/octet-stream`，`--data-binary "@file"`，Header `Authorization: token <tok>`）
- 打 tag 要带提交身份：`git -c user.name=shenglihalisen -c user.email=shenglihalisen@users.noreply.github.com tag -a vX -m "..." HEAD`，然后 push tag。
- 历史：`v0.6.80-yg.14`（id 499695360）的 exe 资产**缺失**（当时代理超时；只有 rpk）；被 **`yg.15`（id 499802186）** 取代，yg.15 两资产齐全。不要用 yg.14 当最新。
- 更早的 yg.13（id 499572834）也两资产齐全。

### 2.4 其他常用路径

- Python（脚本用）：`C:\Users\小蛋糕\.dsh\dsh-runtimes\dsh-primary-runtime\dependencies\python\python.exe`
- Node：`C:\Program Files\nodejs\node.exe`
- 用户主 DSH_HOME：`C:\Users\小蛋糕\.dsh`（默认 DSH，有自己的 settings.yaml / .credentials.yaml）
- DSH 安装目录（`$env:DSH_INSTALL_DIR`）：
  `D:\app\dsh\resources\app\dsh\node_modules\@deepseek-ai\dsh`
  CLI 入口：`<它>\lib\bin.js`；Node 包兄弟目录在 `D:\app\dsh\resources\app\dsh\node_modules\@deepseek-ai\`。
- 岛仔独立 DSH_HOME：`C:\Users\小蛋糕\AppData\Roaming\Daozai\dsh-home`（见下节）
- 本机 DSH Web GUI：`http://127.0.0.1:3171`（主 DSH 的，不是岛仔 AI 内核；不要混）
- cua 桌面工具：本会话里 `cua.getCapabilities/listApps/getState/getApp` 可用，但窗口对象没有截图/点击/无障碍方法（只有 app 级方法且 app-scoped keyboard/accessibility 不支持）。因此无法靠 cua 点开 AI 分栏；**真机点击验证仍未完成**。不要在此浪费时间，除非环境变了。

---

## 3. 独立 DSH 内核（`dsh_sdk`）——最终架构

### 3.1 数据流

```
岛仔 App
 └─ Workbench Tab::Ai → src/office/tabs.rs::draw_ai_native()
      ├─ !cfg!(test) → crate::dsh_sdk::ensure_started()  // 每帧；3s 节流
      ├─ 空态/有消息 → 原生 egui UI（见 §4）
      └─ 发送 → crate::dsh_sdk::prompt(text)（点击 & Enter 都是）
                │
                ▼
        %APPDATA%\Daozai\dsh-home  (DSH_HOME)
        node <DSH_INSTALL_DIR>\lib\bin.js --profile daozai-sdk
        stdin/stdout 换行分隔 JSON-RPC（@deepseek-ai/dsh-sdk-jsonrpc-server）
                │
                ├─ initialize {cwd, provider:"magpie", model:"auto/deepseek-v4.1-flash"}
                ├─ session/prompt {sessionId:"daozai-<epoch秒>", contentBlocks:[{type:"text",text}]}
                └─ stdout: session.event / session.status → reader 转成 ai_native DTO
                                             │
                                             ▼
                                   crate::ai_native::NativeState（仅作 UI 数据模型）
```

- **不再用主 DSH 的 sessionController**：`src/plugin_notice.rs` 里 `Action::DshSessions/DshState/DshEvent/DshCommandResult` 全改 no-op，`PollDshCommand` 返回 `Value::Null`。主 DSH 的 `@daozai/deepseek-harness` 插件仍可用于其它通知功能，但不再是 AI 分栏数据源。
- **不要调用** `ai_native::lock().submit_text/new_chat/stop`（旧方法还在但已废弃，会排进没人 poll 的旧队列）。只用 `dsh_sdk`。

### 3.2 `src/dsh_sdk.rs` API（现状）

- `pub fn ensure_started()`：UI 每帧调。若 `stopped` 或 child 存活 → 直接返回；否则有 3s 重试节流（`LAST_TRY: OnceLock<Mutex<Option<Instant>>>`）再 `start()`。**只尝试自动启动，不显示错误给用户**。
- `pub fn start() -> Result<(), String>`：
  - 若已有存活 child 直接 Ok；否则 spawn `node.exe <DSH_INSTALL_DIR 或 fallback>\lib\bin.js --profile daozai-sdk`，env `DSH_HOME=<APPDATA>\Daozai\dsh-home`，stdin/stdout piped，stderr null。
  - fallback 路径：`D:\app\dsh\resources\app\dsh\node_modules\@deepseek-ai\dsh`（曾写错成少了 node_modules 的路径，已修）。
  - spawn 后清空 `session_id`/`stopped`，发 `initialize`（id=1，`cwd=std::env::current_dir()`，provider/model 见上）。
  - reader 线程：**`BufReader::read_until(b'\n')` + `String::from_utf8_lossy`**（不能 `lines().map_while(Result::ok)`：Node 在 Windows 控制台编码输出可能含非法 UTF-8，会让线程静默退出！）。读每行 JSON：
    - `id==1 && result` → `ready=true`
    - `method=="session.status"` → 若 selected 空则设 `selected=sessionId,cursor=0`；`state.running = status=="running"`，`state.active` 同步。
    - `method=="session.event"` → 取 params.sessionId / event.seq/type；映射：
      - `turn/start`→`turn_start`，`turn/end`→`turn_end`
      - `assistant/message`：`event.data.message.content[].text`（type=="text"）拼接→`text`
      - `tool/call`→`tool_call`（name=call.data.name, call_id=data.callId, args=data.arguments）
      - `tool/result`→`tool_result`（call_id=data.message.toolCallId, is_error=data.message.isError）
      - `assistant/attempt` 及其它未知→`reasoning` 空文本占位（推进 seq，避免 ai_native cursor 缺口排队 read）
      - 若 selected 为空先设 selected=sid,cursor=0；调 `crate::ai_native::lock().apply_event(json!({session_id,seq,kind,text,name,call_id,args,is_error}))`。
    - 注意：`ai_native.apply_event` 要求 seq 连续且 `seq > cursor`；第一帧 seq=0 会被忽略（cursor 初始 0），后续 1,2,… 正常推进。
- `pub fn prompt(text: &str) -> bool`：
  - 若 `stopped`：清 stopped、`start()`，**本次返回 false**（用户需要再点发送；输入不会丢，UI 只在 true 时清空）；若 `!ready` 返回 false。
  - `session_id.get_or_insert_with(|| format!("daozai-{}", SystemTime now UNIX_EPOCH as_secs))`；发 `session/prompt`（id=2，contentBlocks text）。成功 true。
- `pub fn stop()`：kill+wait child、stdin=None、ready=false、**stopped=true**；把 `ai_native.state.running/active=false`。之后每帧 `ensure_started` 不会再自动拉起；`new_chat()` 或 `prompt()` 可恢复。
- `pub fn new_chat()`：`session_id=None, stopped=false`；清 `ai_native.messages/cursor/selected/running/active`。**不取消旧内核里正在跑的 turn**（旧 session 可能继续发事件；实测未遇到严重问题，但这是潜在边界）。
- `#[cfg(test)] #[ignore] fn sdk_smoke()`：重置 ai_native → `start()` → 等 ready → 设置新 session_id `smoke-<pid>` → `prompt("只回两个字：在的")` → 等 `messages` 出现 `kind=="text"`；最后 stop。调试打印 `DBG ...`。

### 3.3 独立 DSH_HOME（本机状态，**不在仓库里**）

`C:\Users\小蛋糕\AppData\Roaming\Daozai\dsh-home`：

- `profiles\daozai-sdk\`：**当前生效的 AI 内核 profile**。
  - 由 `node <DSH_INSTALL_DIR>\lib\bin.js --profile daozai-sdk --from-default-profile sdk-preset --dump-config` 创建（用 **sdk-preset**，不是 sdk-minimal：后者/`sdk` 都缺 `agentPresets` 服务，daozai-slim preset 无法激活）。
  - `package.json` bundles：`@deepseek-ai/dsh-base`、`@deepseek-ai/dsh-sdk-app`、`@deepseek-ai/dsh-sdk-preset`、`@daozai/dsh-slim-preset`（后者由 `... plugin --profile daozai-sdk add <repo>\integrations\daozai-slim-preset` 装入）。
  - `cordis.patch.yml`：包含 `- id: agent-preset-registry` → `config.default: daozai-slim`（让 SDK 新建 session 用岛仔小助手 preset；否则默认 standard coding agent）；还包含 DSH 导入的 `llm-pi-ai.providers.magpie` 配置。
- `profiles\daozai\`：Web 模板（`dsh-web`，含 daozai-slim）是 WebView2 实验残留，**当前 AI 不用它**。`dsh_web.rs` 已在 `09f52fd` 删除。
- `sessions\`：独立 session 日志（JSONL）。里面有旧的 **`daozai-ai` 污染会话**（之前多次失败尝试写入错误 transcript，导致 smoke 永远无 text）；现在新 session id 用 `daozai-<epoch>`，不要复用 `daozai-ai`。可在确认不再需要后清理旧 session 目录，但先备份。
- `settings.yaml.imported`（10959 B）：从主 `C:\Users\小蛋糕\.dsh\settings.yaml` 复制/导入的 Magpie provider 配置；`settings.yaml` 本身被 DSH 导入后改名，providers 已写进 `daozai-sdk\cordis.patch.yml`。
- `.credentials.yaml`（344 B，从主 `~/.dsh/.credentials.yaml` 复制；含 `refs.MAGPIE_GATEWAY_KEY` 等）；`.credentials.yaml.bak`（1125 B，本 home 旧凭据，含 device token）。**敏感文件，勿输出内容/提交**。
- 主 DSH 的 Magpie provider（参考）：`settings.yaml` 中 `llm-pi-ai.providers.magpie`：`apiKeyEnv: MAGPIE_GATEWAY_KEY`, `api: openai-completions`, `baseURL: http://127.0.0.1:3425/v1`；models 包括 `auto/glm-5.3`、`auto/deepseek-v4.1-flash`、`auto/mimo-v2.6-pro` 等。当前 `dsh_sdk` 用的是 `auto/deepseek-v4.1-flash`。如果 Magpie 端口/密钥变了，要同步更新独立 home 的 settings/patch/credentials。
- **新机器/重装要重建这些 profile 与凭据**（Release 只带 exe/rpk，不带 `%APPDATA%\Daozai\dsh-home`）。重建步骤：上述 `--from-default-profile sdk-preset` → `plugin add integrations\daozai-slim-preset` → 写 `cordis.patch.yml`（default daozai-slim + magpie provider）→ 复制 settings/credentials（安全处理）。否则 `dsh_sdk` 会启动失败或没有凭据。
- 之前还有 `dsh_home` 下的 `storages`、`.anonymous-user-id` 等 DSH 自建文件。

### 3.4 本轮踩过的坑（务必知道）

1. **sdk-minimal / sdk 模板缺 `agentPresets` 服务** → 必须 `sdk-preset` 模板；warning 是 `preset-daozai-slim ... waiting for service: agentPresets`。
2. **initialize 必填 `cwd, provider, model`**；不传报 `paths[0] must be string` 或 `no adapter registered for provider "undefined"`。
3. **provider `deepseek-official` 无 API key**：`MISSING_CREDENTIAL`；改 `magpie` + 复制 settings/credentials。
4. **旧 session `daozai-ai` 污染**：换新 `daozai-<epoch>` 后才通过；不要复用固定旧 id。
5. **Node stdout 非法 UTF-8**：用 raw bytes + lossy（`from_utf8_lossy`）读，不要 `.lines()`。
6. **`ensure_started` 每帧调用**：没有节流时子进程崩溃会每帧 spawn；已有 3s 节流，但没有 UI 错误提示。
7. **WebView2 方案已被用户否决**（见 §5）。
8. **上传 exe 大文件**：代理慢，必须 `--limit-rate 100k --max-time 900`；否则误以为挂死。

---

## 4. 界面（原生 egui）现状

### 4.1 文件与函数

- `src/office/tabs.rs::draw_ai_native`：**当前 AI 分栏唯一绘制入口**（`draw_ai` 开头直接调它并 return；旧 `draw_ai` 是死代码，可清理）。
- `src/office/mod.rs::ai_input`：实际文字输入框（egui TextEdit，id `office-ai-input`），只在 `self.office.typing` 时由 `app.rs` 调 `office_input` 画；**Enter 发送**：`if !text.is_empty() && crate::dsh_sdk::prompt(&text) { self.ai.input.clear(); }`（已修）。
- `src/office/mod.rs` 里 `office_start_typing` 置 `office.typing=true, focused=false, selected=0`；`office_stop_typing` 清 `office.query`（不是 `ai.input`）。点击折叠态输入框命中区 → `office_start_typing()` → 下一帧变展开态。
- `src/ai.rs` 的 `State` 仍保存旧 `input`, `messages`, `permission`, `ui_tab`, `menu_open` 等（`ai.input` 实际用于新 UI 输入框绑定）；新增 `ui_tab` 在 `ai::State`。
- `src/ai_native.rs`：原 DSH 桥的 DTO/状态机；现在**只作 UI 数据模型**（由 `dsh_sdk` 灌入），仍有 `submit_text/new_chat/stop/pending_command` 旧方法不要用。`NativeState::new()` 用于测试重置。

### 4.2 行为（用户明确要求）

- **进入 AI 分栏 = 默认新对话**：`draw_ai_native` 的折叠条件：`messages.is_empty() && !self.office.typing && self.ai.input.is_empty()`。
  - 空态：整块白底圆角面板，居中只一条输入框（占位「发消息或创建任务，/ 调用指令，@ 文件或对话」+ ＋ 完全权限 + DeepSeek V4.1 Flash + 蓝色 ↑），**不画顶部标题/tab/消息**，直接 `return`。
  - 点击输入框 → `office_start_typing` → `typing=true` → 下一帧走展开态；**展开态深色**：底 `#151517`、ink `(236,237,242)`、sub `(150,153,162)`、line `(50,50,54)`，顶部「会话名 + 标准模式 + ＋新对话 + ···」、「对话 / 轨迹」tab、feed（`思考 · …` / `› 运行命令 · …` / 文字行）、底部深色 composer（44,44,46）、蓝色按钮（运行中显示白方块 stop，否则 ↑）。
  - 顶栏按钮命中：`office-ai-new` → `dsh_sdk::new_chat()`；`office-ai-menu` 开关菜单；`office-ai-tab-chat` / `office-ai-tab-trace` 切 `self.ai.ui_tab`（0 对话/1 轨迹）；轨迹页显示 `#seq kind text`。
  - 发送按钮：`office-ai-send`（折叠态 & 展开态各一处）→ 仅在 `dsh_sdk::prompt(&text)==true` 时清空 `self.ai.input`。
  - `office-ai-stop` → `dsh_sdk::stop()`。
- 已知 UI 细节：
  - 展开态仍按原 DSH 风格手绘（egui），**不是像素级 DSH**；用户反复嫌「难看/粗糙」，但最后要求**原生不要 WebView2 套壳**，所以当前是原生 egui 近似。不要擅自改回 WebView2。
  - 折叠态实际 TextEdit 由 `office_input` 在 `office.typing` 时才显示；空态下未 typing 不画 TextEdit，不会在底部多出输入框。
  - 主题色/间距来自 `dsh-client-ui-theme/src/styles/design-platform.css` 等（中性 bluish-950/875/850/700、brand blue #4176e6 等）；之前多次改过颜色/间距，最终深色展开态是 `#151517`。
  - 消息区只显示最近 10 条（`messages.iter().rev().take(10)`），行宽 `chars.chunks(30)`，文本用 `crate::ai::one_line` 压缩换行；不是完整 Markdown 渲染。
  - 顶部 `轨迹` 页/菜单很简化；`ui_tab` 存在 `ai::State`，不是持久化设置。

### 4.3 渲染截图

- `docs/ui/real-render/ai-tab-empty.png`：空态白底单输入框。
- `docs/ui/real-render/ai-tab-native.png`：深色展开对话页（含运行中状态）。
- `docs/ui/real-render/ai-tab-long.png`、`ai-tab-typing.png`、`ai-tab-loading.png`：其它 preview 状态。
- 旧 Pillow 设计稿在 `docs/ui/*.py/png`，用户已否定，不要当规范。
- `docs/ui/real-render/dsh-web-original-600x346.png` 是之前 Edge headless 截的 DSH 原版 Web UI（WebView2 时代参考），已不是当前实现。

---

## 5. 已否决 / 已废弃的路线（不要走回头路）

- **WebView2 嵌 DSH 原版 Web UI**：用户说「原生，不要套壳」→ 全部撤回：`src/dsh_view.rs` 删、`webview2-com`/`windows62` 依赖删、`draw_ai_native` 里 `dsh_web::request_start/dsh_view::ensure` 删、`src/dsh_web.rs` 删（`09f52fd`）。`Cargo.toml` 不应再有 webview2；`Cargo.lock` 里可能还有传递包残留吗？检查 `grep webview2` 应为空（若 lock 残留可 cargo update 清理）。
- **主 DSH 的 `sessionController` 作为 AI 数据源**：已断（plugin_notice Dsh* no-op）。不要再把 `dsh_sessions/dsh_state/dsh_event` 接回 `ai_native`（会混主 DSH 会话、违反用户「不共内核」）。
- **`ai_native::submit_text/new_chat/stop`**：旧方法，不再调用；Enter 和两个按钮都用 `dsh_sdk`。
- **`docs/dsh-isolated-kernel-plan.md` 的 Round 10 状态段落**是历史中间状态（当时说 ai_native 仍接主 DSH 插件），已被后续 `ef7b140` + `dsh_sdk` 取代。看本文件为准（已在文档顶加了提示）。
- **`docs/dsh-ui-native-port.md`** 是 WebView2 方案文档，已被用户否决（已加顶注）。

---

## 6. 测试与验证证据（最近一次）

- 全量（修复前 `eeea0bb`）：`2195 passed; 0 failed; 159 ignored; 0 measured; 0 filtered out; finished in 1034.83s`，exit 0。
- `cargo check --features record --lib`（`09f52fd`）：0 errors，Finished dev 25.43s（增量）。
- `dsh_sdk::tests::sdk_smoke`（`09f52fd`）：**1 passed，10.04s**，得到 `text(6字)`；修复前几次：7.10s/8.52s 也通过；不设 `DSH_INSTALL_DIR` 时 6.97s 通过（兜底路径验证）。
- `office_ui_tests::ai_tab_preview`：4 passed（`09f52fd` 前 `87e0ea7` 时 4 passed；清理只动 dsh_sdk/lib，不影响）。
- `ai_native`：11 passed；`plugin_notice`：15 passed（断源后）。
- Release 核验：yg.15 API `assets=2`，exe 47,764,480 uploaded、rpk 35,971 uploaded；yg.13 也 `assets=2`。
- 部署哈希一致（见 §0）。

---

## 7. 未完成 / 已知风险 / 建议下一步

按优先级：

1. **真机 UI 端到端没手动点过**：cua 拿不到岛仔主窗接口；`sdk_smoke` 覆盖了 `dsh_sdk`→`ai_native`，但 `draw_ai_native` 的按钮/Enter 真正触发未在真实窗口里验证。新 Agent 最好让用户点一下，或用别的 UI 自动化。
2. **UI 可能仍被嫌丑**：现在是原生 egui 手绘近似 DSH（不是原版）。用户最后要「原生不要套壳」，所以只能继续打磨 egui 版式/字体/留白；改前先看 `docs/ui/real-render/*.png` 真图。
3. **独立 DSH_HOME 仅本机存在**：换机/清 APPDATA 后要按 §3.3 重建；Release 不包含 profile/settings/credentials。`dsh_sdk::start` 失败时 UI 没错误提示（只是不回复）；建议加状态错误显示。
4. **`stop()` 后首次 `prompt()` 返回 false 并后台重启**：用户需再点一次发送（输入保留）；可优化成自动排队/等 ready 后补发。`stop()` 后 `ensure_started` 因 stopped 不会自动重启（正确）。
5. **`new_chat()` 不 cancel 旧 turn**：旧内核会话可能继续发事件，可能在新会话里混入旧事件；可加旧 session 事件过滤/取消。
6. **reader 未显式 request_repaint**：`dsh_sdk` 后台线程更新 `ai_native` 后，egui 可能要等下一次输入/重绘才显示；若真机回复延迟显示，需要把 `egui::Context` 存起来在 reader 里 `request_repaint()`（当前模块没接 ctx）。
7. **`dsh_sdk::start` cwd = 当前进程 cwd**：从快捷方式启动时 cwd 可能不是预期工作区；若工具路径有问题可改成固定工作目录。
8. **全量测试未在 `09f52fd` 重跑**（只跑了定向）；大改后请重跑。
9. **文档/旧代码残留**：`src/ai.rs` 旧 6 agent 胶囊逻辑/`draw_ai` 旧绘制已死代码；`src/dsh_web.rs` 已删；`docs/embedded-ai-plan*.md`/旧 `docs/dsh-native-*.md` 多为历史方案，以本文件为准。`Cargo.lock` 里可能残留 webview 相关包（源码已不引用，可在下次 `cargo update`/`cargo metadata` 清理）。
10. **`v0.6.80-yg.14` release 缺 exe**：被 yg.15 取代；若要保持 release 整洁可删除/标注 yg.14。
11. **凭据**：`%APPDATA%\Daozai\dsh-home\.credentials.yaml` 和 `.bak` 含敏感内容，不要读出来/打印/进 git；主 DSH 的 `~/.dsh/.credentials.yaml` 同理。MAGPIE gateway 若轮换密钥要同步。
12. **本机进程**：daozai 可能有多进程（`--mcp` 子进程），杀的时候 `Get-Process daozai | Stop-Process -Force` 再部署；DSH 插件宿主可能自动重启 `--mcp`。没有打开 AI 分栏时看不到 `daozai-sdk` node 是正常的（`ensure_started` 只在 `draw_ai_native` 非 test 时调用）。

---

## 8. 新 Agent 建议的第一轮动作

1. `Get-Content HANDOFF.md`（本文件）+ `AGENTS.md`。
2. 核对：
   - `git -C D:\workbuddyprojets\2026-11-28-22-04-31\daozai status --short`（应干净）
   - `git log --oneline -3`（应能看到 `09f52fd` 和它之后的 HANDOFF 文档提交，或用户后续提交）
   - `Get-Process daozai`、`Get-FileHash D:\tools\daozai-dev\daozai.exe`
3. 若用户报 bug：先看 `draw_ai_native` / `ai_input` / `dsh_sdk.rs`，改完跑：
   - `cargo check --features record --lib`
   - `office_ui_tests::ai_tab_preview`（更新 `docs/ui/real-render` 真图）
   - `dsh_sdk::tests::sdk_smoke --ignored --nocapture`（需 Magpie gateway 在 `127.0.0.1:3425` 可用、`%APPDATA%\Daozai\dsh-home` 完好）
   - 发版：构建 release → tag → GitHub release → 用 curl 限速 100k 传 exe + 传 rpk → 部署 → 校验 SHA256。
4. 用户交代「全部查一下」之类：要读代码/进程/release 表，不要把之前的口头总结当事实；本轮曾发现 Enter 键漏改、兜底路径错、stop 自动重启等真 bug。

---

## 9. 关键提交索引（按时间倒序）

- `09f52fd` 审计收尾：ensure_started 3s 重试节流，删除 dsh_web.rs；cargo check 0 + sdk_smoke 1 passed 10.04s。**最后功能代码提交 = v0.6.80-yg.15**
- `87e0ea7` 全面审计修复：Enter 发送改 dsh_sdk::prompt；发送失败不清输入；DSH_INSTALL_DIR 兜底路径；stop stopped 标志。
- `eeea0bb` 真实 UI sessionId 换新；dsh_sdk::new_chat；＋新对话改调它。
- `c6dafdc` provider→magpie、stdout read_until+lossy、smoke 新 session id。
- `c52fab2` 去 ensure_once 让 stop 后可重启；DSH_INSTALL_DIR 兜底（路径后来在 87e0ea7 修正）。
- `ef7b140` 断开主 DSH 数据源：plugin_notice Dsh* no-op；删 ai_native.new_chat 调用。
- `9ca4659` draw_ai_native 改走 dsh_sdk。
- `9d53819` dsh_sdk reader 的 session.event→ai_native DTO 转换。
- `60feaad` 写 dsh_sdk.rs。
- `ce90a58` 原生 egui 折叠新对话态 + 深色展开。
- `42fc223` 撤 WebView2 套壳。
- 更早：`b56bbf3` DSH 原版 web 600×346 截图；`65119dd`/`b78b946` DSH 风 UI；`1055333`/`e0b3db9` WebView2 方案（已废弃）；`f38c53f` v0.6.80-yg.6 等。

---

## 10. 需要新 Agent 确认的「用户意图」清单

- 用户对小蛋糕 AI 分栏的最终要求（时间顺序）：
  1. 「你这个界面也还是抄 dsh 的 ui 吧，你画的太难看了」
  2. 「我想要这个样子的，而不是你那样太难看了，直接抄过来」
  3. 「把他独立出来，不要和 dsh 共用一个内核」
  4. 「开始吧，但是你的这个做的好难看啊，就不能完全移植过去吗，太难看了，像 dsh 的一样不行吗」
  5. 「我要求一模一样，只是尺寸不同」
  6. 「能不能进来就是默认新对话，然后就只显示一条对话框，在输入东西之后再展开，然后变成黑色的」
  7. 「开始吧，我想要原生的，不要套壳的」→ 撤销 WebView2
- 也就是说：**用户想要 DSH 同款 UI（默认新对话=一条输入框，输入后展开深色对话页）+ 独立内核 + 原生（不套壳）**。目前做的是 egui 原生近似 DSH，不是真正 DSH 原版 UI；如果用户仍嫌丑，需要继续打磨 egui 版式/视觉（但不要擅自重新引入 WebView2，除非用户明确改口）。
