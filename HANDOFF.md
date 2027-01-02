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

---

## 11. 不确定时看哪些文件（阅读地图）

> 先看「当前权威」再看「历史参考」。行号会随提交变化，按符号名搜。

### 11.1 代码：AI 相关（最常用）

| 想弄清什么 | 看哪里 |
|---|---|
| AI 分栏现在到底画了什么、按钮命中区、空态/深色态 | `src/office/tabs.rs` → `pub(super) fn draw_ai_native`（当前约 L980 起）；旧的 `draw_ai` 在约 L1115，已死代码 |
| 输入框实际绑定、回车发送 | `src/office/mod.rs` → `fn ai_input`（约 L655）；`app.rs` 约 L4636 的 `office_input(...)` 调用条件；`office_start_typing`/`office_stop_typing` 在 `src/office/mod.rs` 约 L225/L231 |
| AI 输入/菜单/页签状态字段 | `src/ai.rs` → `pub struct State`（含 `input`, `messages`, `permission`, `ui_tab`, `menu_open` 等；`ui_tab` 约 L38） |
| 独立内核启动/停止/发送/新对话 | `src/dsh_sdk.rs` → `ensure_started`（约 L103）、`start`、`prompt`（约 L85）、`stop`（约 L100）、`new_chat`（约 L134）、`tests::sdk_smoke` |
| 独立内核事件→UI 数据模型转换 | `src/dsh_sdk.rs` reader 线程（`session.event` 分支） |
| `ai_native` 状态机、DTO、事件过滤/seq 规则 | `src/ai_native.rs` → `pub struct NativeState`（约 L190）、`apply_event`（约 L299）、`apply_event_list`（约 L336）；`submit_text`/`new_chat`/`stop` 在约 L436/L456/L464（**旧方法，别调用**） |
| 主 DSH 插件桥为什么不再给 AI 供数据 | `src/plugin_notice.rs` → `Action::DshSessions` 等（约 L529 起，全部 no-op）、`Action::PollDshCommand` 返回 `Value::Null`（约 L533） |
| 主 DSH 侧插件（通知/审批桥，非 AI 数据源） | `integrations/deepseek-harness/index.mjs`；已同步到 `C:\Users\小蛋糕\.dsh\daozai-harness-adapter\index.mjs`（改插件后要重载主 DSH 才生效）；`docs/dsh-bridge-contract-v1.md`、`docs/dsh-plugin-contract.md` |
| 精简 preset 内容 | `integrations/daozai-slim-preset/package.json`、`integrations/daozai-slim-preset/cordis.patch.yml`、`docs/dsh-slim-preset.md` |
| 模块导出 | `src/lib.rs`（`pub mod dsh_sdk;`、`pub mod ai_native;` 等；已无 `dsh_web`） |

### 11.2 测试 / 真渲染

| 想弄清什么 | 看哪里 |
|---|---|
| 真渲染 `shot()` 怎么用、AI 分栏 preview 测试 | `src/office_ui_tests.rs`，搜 `ai_tab_preview` / `DAOZAI_OFFICE_PREVIEW_DIR`；测试名（前缀 `office_ui_tests::ai_tab_preview`）包括 `ai_tab_preview_dsh_native`、`ai_tab_preview_long_and_error`、`ai_tab_preview_typing`、`ai_tab_preview_selected_no_messages` |
| AI preview 输出图 | `docs/ui/real-render/ai-tab-empty.png`（白底单输入框）、`ai-tab-native.png`（深色展开）、`ai-tab-long.png`、`ai-tab-typing.png`、`ai-tab-loading.png`；`dsh-web-original-600x346.png` 只是旧 WebView2 时代截的 DSH 原版参考，已不是当前 UI |
| `sdk_smoke` 的真实端到端 | `src/dsh_sdk.rs` 末尾 `#[cfg(test)] mod tests`；只跑：`cargo ... test ... -- --test-threads=1 --ignored dsh_sdk::tests::sdk_smoke --nocapture`；依赖 Magpie gateway 与 `%APPDATA%\Daozai\dsh-home` |
| `ai_native` 单测 | `src/ai_native.rs` 的 `#[cfg(test)] mod tests`；跑 `... --lib -- --test-threads=1 ai_native` |
| 插件桥测试 | `src/plugin_notice.rs` 内测试；跑 `... --lib -- --test-threads=1 plugin_notice` |

### 11.3 DSH 自己的文档/源码（在 `$env:DSH_INSTALL_DIR` 下）

- `docs/user/guide/python-sdk.zh.md`：SDK profile/独立 home 概念、`dsh_home`/`profile`/sessions。
- `..\dsh-sdk-protocol\src\types.ts`：**SDK JSON-RPC wire types**（`InitializeParams`、`SessionPromptParams`、事件形状）——最容易查字段。
- `..\dsh-sdk-jsonrpc-server\README.zh.md`：`initialize`/`session/prompt`/事件通知/agentPreset 挂载/缺省默认值等行为。
- `..\dsh-agent-preset-registry\README.zh.md`：`agent-preset-registry` 的 `default` 字段含义（未指定时用 default；没有 default 会 `agent-preset/no-default`）。
- `..\dsh-sdk-preset\cordis.patch.yml` / `README.zh.md`：sdk-preset 模板的默认行（`agent-preset-registry` 等）。
- `..\dsh-sdk-minimal\README.zh.md` / `..\dsh-sdk-app\README.zh.md`：最小 SDK 模板与 SDK stdio 应用。
- `..\dsh-api-gateway\README.zh.md` / `..\dsh-api-remotes\README.zh.md`：为什么没走 HTTP API（`/api` 是认证 WebSocket/Remote 协议，不是简单 REST）。
- `..\dsh-client-ui-theme\src\styles\design-platform.css`：DSH 颜色 token（`--dsw-static-neutral-bluish-950/875/850/700`、`--dsw-alias-*`、`--dsw-radius-*` 等）。
- `..\dsh-client-ui-conversation\src\client\skeleton\InputBar.module.css`：DSH composer 的 padding/圆角/字体/阴影。
- `..\dsh-client-ui-chat\src\client\chat\MessageItem.module.css`、`..\dsh-client-ui-conversation\src\client\user-text\UserText.module.css`：消息/用户气泡布局参考。
- `docs/user/guide/providers.zh.md`、`network-proxy.zh.md`、`computer-use.zh.md`：provider/凭据/代理/电脑操作。

### 11.4 本机独立内核配置（不是仓库文件）

- `%APPDATA%\Daozai\dsh-home\profiles\daozai-sdk\cordis.patch.yml`：**最终生效的 preset 默认值 + Magpie provider 配置**。
- `...\profiles\daozai-sdk\package.json`：bundles 清单（dsh-base / sdk-app / sdk-preset / @daozai/dsh-slim-preset）。
- `...\profiles\daozai-sdk\` 内 `sessions/`、`storages/`：DSH 运行时数据。
- `%APPDATA%\Daozai\dsh-home\.credentials.yaml`、`.credentials.yaml.bak`：**敏感**；`.bak` 是本 home 旧凭据（device token 等），当前使用的是从主 `~/.dsh` 复制来的 344B 那份。
- `%APPDATA%\Daozai\dsh-home\settings.yaml.imported`：从主 `~/.dsh/settings.yaml` 导入后的原件（providers.magpie 等）。
- 主 `C:\Users\小蛋糕\.dsh\settings.yaml`：Magpie provider（`apiKeyEnv: MAGPIE_GATEWAY_KEY`, baseURL `http://127.0.0.1:3425/v1`, models `auto/glm-5.3`、`auto/deepseek-v4.1-flash` 等）。
- 主 `C:\Users\小蛋糕\.dsh\.credentials.yaml`：`refs.MAGPIE_GATEWAY_KEY` 等（敏感）。

### 11.5 仓库文档状态表（别拿旧文档当现状）

| 文件 | 状态 / 用途 |
|---|---|
| `HANDOFF.md` | **当前权威交接文档**（本文件） |
| `AGENTS.md` | 长期规则（分支/工作树/发版）；**路径是旧的 `D:\A-TangHao\...`**，以实际 cwd/本文件 §0 为准；发版规则提到 `scripts/release-local.ps1`，但本轮用 curl 手工发版 |
| `README.md` | 项目总体介绍/功能说明；不是本轮 AI 实现细节的权威 |
| `docs/dsh-bridge-contract-v1.md` | 主 DSH 插件 ↔ 岛仔的旧桥接契约；对通知/审批桥仍有参考价值，但 `dsh_*` 已不再是 AI 数据源 |
| `docs/dsh-native-integration-plan.md`、`docs/dsh-native-option-analysis.md` | 早期选型/技术方案（全量 DSH 直连 vs 内嵌小 agent）；历史，不是最终实现 |
| `docs/dsh-slim-preset.md` | daozai-slim preset 的组成/保留工具，仍有参考价值 |
| `docs/dsh-plugin-contract.md` | 审批/插件契约，另一条通知桥线；不要和 AI 数据源混 |
| `docs/ai-tab-implementation.md` | 2026-12-26 旧 AI 分栏实现（自研旧 AI），已过时 |
| `docs/embedded-ai-plan.md` / `v2` / `v3` | 更早的自研内嵌 AI 方案（v3 自己就注明改走 DSH 原生）；历史，过时 |
| `docs/dsh-isolated-kernel-plan.md` | 独立内核方案；顶部已加「已被 HANDOFF 取代」提示；Round 10 状态段是中间态 |
| `docs/dsh-ui-native-port.md` | WebView2 嵌 DSH 原版网页方案；顶部已加「已废弃/用户否决」提示 |
| `docs/dsh-native-integration-plan.md` 等 `docs/*.md` 中其它非 AI 文档（mail/quota 等） | 其它模块，和本交接无关，不要误改 |
| `docs/ui/*.py`、旧 Pillow 设计稿 | 用户否定的旧 UI 设计，不是规范 |

### 11.6 外部共享记忆（可选）

- `D:\agentsharememory\AGENTS.md`：本机多 Agent 共享记忆入口；`core/04-环境与坑点.md` 记环境限制；`core/02-项目全景.md` 项目状态；`_secrets/05-密钥与授权.md` 凭据集中位置（**可读不可复制到仓库/日志/输出**）；写入只能追加 `journal/dsh.md`，改 `core/`/`memory/` 要走 `inbox/` 申请。
- magpie memory（若当前工具可用）：用户偏好/长期规则（m_2c592be9dae9 等）。

---

## 12. 全部坑点大全（踩过 / 验证过 / 需要小心）

### 12.1 DSH profile 与 SDK 协议

1. **DSH CLI 必须在正确的 `DSH_HOME` 下跑**：`node <DSH_INSTALL_DIR>\lib\bin.js --profile daozai-sdk ...`，且 `$env:DSH_HOME='%APPDATA%\Daozai\dsh-home'`。不设会去 `~/.dsh` 用错 profile。
2. `--from-default-profile <name>` 会**替换已有自定义 profile**；我们曾用 `sdk-minimal` 建 `daozai`，后用 `web` 覆盖成 Web 模板；最后给 SDK 新建 `daozai-sdk` 用 `sdk-preset`。不要对正在用的 `daozai-sdk` 随便跑 `--from-default-profile`（会丢 daozai-slim 和 patch，要重装重写）。
3. `sdk-minimal` 和 `sdk` 模板**缺 `agentPresets` 服务**：warning `preset-daozai-slim (@deepseek-ai/dsh-agent-preset): pending (waiting for service: agentPresets)`；用 **`sdk-preset`** 模板才有。
4. `sdk-preset` 默认 `agent-preset-registry.default` 是 `standard`（或 ptc 文档处），不是 daozai-slim；必须 patch `agent-preset-registry.config.default: daozai-slim`，否则 system prompt 是 "You are a coding agent..."。
5. `--dump-config` 能验证 profile 合并；`plugin --profile daozai-sdk add <repo>\integrations\daozai-slim-preset` 安装本地 link 包；用 `--from-default-profile` 后要**重新 add**。
6. `initialize` 参数缺 `cwd` 会报 `The "paths[0]" argument must be of type string. Received undefined`；缺 provider 会报 `no adapter registered for provider "undefined"`；必须 `{cwd, provider:"magpie", model:"auto/deepseek-v4.1-flash"}`（完整字段见 types.ts）。
7. `initialize` 的 result 可能 4~5 秒后才到；**不能固定 sleep 3 秒后就 `session/prompt`**，否则报 `SDK server is not initialized`。必须等 id=1 result。
8. `session/prompt` 用未知 `sessionId` 会懒创建；旧 `daozai-ai` 会话被多次失败尝试写坏（错误 transcript），之后所有请求都没 assistant text。**永远用新 id（`daozai-<epoch>` / `smoke-<pid>`）**，不要复用 `daozai-ai`。
9. `deepseek-official` 路由需要 `DEEPSEEK_API_KEY`，独立 home 没有 → `assistant/attempt` 的 `finish.reason` 为 `MISSING_CREDENTIAL`，然后直接 `turn/end error` 没有 `assistant/message`。主 DSH 用的是 `providers.magpie`（`MAGPIE_GATEWAY_KEY`），所以独立 home 也要配置 magpie + 凭据。
10. 复制主 `settings.yaml` 到独立 home 后，DSH 会把它导入为 `settings.yaml.imported` 并把 providers 写进 `daozai-sdk\cordis.patch.yml`；不要惊讶原文件不见了。凭据 `.credentials.yaml` 复制后原 home 的那份 1125B 被我们备份成 `.credentials.yaml.bak`。
11. 凭据含密钥：**不要 `Get-Content` 到输出、不要写进 git/文档/回复**。本文档只写文件名/大小/键名。
12. SDK JSON-RPC 是 newline-delimited JSON（每行一帧）；stdout 只允许 JSON-RPC。Node 在 Windows 控制台可能输出非 UTF-8 字节（中文 system message 等）；Rust 端必须 raw bytes + `from_utf8_lossy`，**不能用 `BufReader::lines()` + `map_while(Result::ok)`**（会在第一条中文行静默终止 reader 线程，导致 ready=true 但永远无事件）。
13. `session.event` 事件 `seq` 连续；`ai_native.apply_event` 对 `seq <= cursor` 丢弃，对缺口会 queue 一个旧式 `read` 命令（没人处理）。所以每个 SDK 事件（包括不认识的 `system/message`、`user/message`、`request/header`、`assistant/attempt`、`step/end` 等）都要以 `reasoning` 空文本占位调用 apply_event 推进 cursor。seq=0 第一帧因 cursor=0 会被忽略，没关系。
14. `assistant/message` 的正文在 `event.data.message.content[]`（type=="text" 的 `.text`），不是 `event.data.text`。`tool/call` 的 `data.callId`/`name`/`arguments`；`tool/result` 的 `data.message.toolCallId`/`isError`。
15. `session.status`（`running`/`idle`）不在 `session.event` 里，是单独 method；要单独处理更新 running/active，否则 UI 一直显示运行中。
16. DSH API Gateway 的 `/api` 是认证 WebSocket/Remote 协议，不是普通 REST，不要试图用 HTTP GET 做数据源（曾查过，放弃走 SDK）。
17. `dsh web` 的 URL 带 `?token=`，直接 curl 会 303；要 `curl -L -c jar -b jar` 才 200 拿 HTML（旧实验用，现在不跑 web）。`dsh web --port 0 --no-open` 会打印 `dsh web: http://127.0.0.1:<port>/?token=...`。
18. `dsh_sdk` 当前 `provider/model` 硬编码在 `start()` 的 `initialize` 中；换模型要改源码/重编，或以后做配置。

### 12.2 本机运行/启动

19. `%APPDATA%\Daozai\dsh-home` 是**本机状态、不在仓库/Release 里**；换机、清 APPDATA、测试环境都会没有。没有它时 `start()` 的 node 子进程会失败/退出，`ensure_started` 每 3s 重试（已节流），UI 没错误提示。
20. `DSH_INSTALL_DIR` 可能没设（尤其从快捷方式/普通用户启动）；`dsh_sdk` 兜底路径是 `D:\app\dsh\resources\app\dsh\node_modules\@deepseek-ai\dsh`（本机实际值），曾写成少 `node_modules\@deepseek-ai\dsh` 的错误路径；已修并在 unset 环境变量下 smoke 通过。
21. `ensure_started()` 每帧调：`stopped || alive` 早退；否则 3s 节流后才 `start()`。没有节流时若 node 立刻崩溃会每帧 spawn；现在最多 3s 一次，但仍会无限重试（没退避上限）。
22. `stop()`：会 kill child、`ready=false`、`stopped=true`、清 running/active。之后每帧 `ensure_started` 不会重启。**stop 后第一次 `prompt()` 会清 stopped、启动内核并返回 false**，用户必须再点一次发送（输入会保留，因为 UI 只在 true 时清空）。这是当前交互的已知小瑕疵。
23. 停止后 `new_chat()` 会清 stopped 并可让下一帧 ensure 启动；`prompt` 的自动重启路径与 `start()` 竞争/返回 false 的逻辑要小心改。
24. `new_chat()` 只清本地 `ai_native` 和 `session_id`，**不发送取消旧 session 的命令**；旧内核会话若还在跑，其后续事件可能继续到达（`selected=None` 后第一帧会被重新设为旧 sid）。若用户报「新对话里混进旧回复」，需要做旧 sid 事件过滤或调 `session/cancel`（协议里查取消方法）。
25. daozai 退出时**没有显式 `dsh_sdk::stop()` 调用**；靠 stdin 关闭让 SDK 服务器退出（未严格验证）。如出现孤儿 `node ... --profile daozai-sdk`，要检查 app 退出钩子。
26. 只在打开 AI 分栏（`draw_ai_native` 非 test）时才会 `ensure_started`；**没打开 AI 分栏时看不到 `daozai-sdk` node 进程是正常的**。`Get-CimInstance Win32_Process -Filter "Name='node.exe'" | Where-Object {$_.CommandLine -match 'daozai-sdk'}` 可查。
27. 部署：先杀所有 `daozai` 进程再复制 exe（DSH `--mcp` 会重启/占用文件）；`Start-Process 'D:\tools\daozai-dev\daozai.exe'`；会有多个 daozai 进程（主进程 + mcp 等）。
28. 从普通启动方式 cwd 可能不同；`dsh_sdk::start` 的 initialize `cwd` 用 `std::env::current_dir()`，可能不是用户期望的工作区。需要固定 cwd 的话要改代码。

### 12.3 前端 UI / egui 坑

29. `src/office/mod.rs::ai_input` 是**实际 TextEdit**（id `office-ai-input`），它由 `app.rs` 在 `self.office.typing` 为 true 时才 `office_input` 画；`draw_ai_native` 自己只画占位/命中区。折叠态白底框点击 → `office_start_typing()` → typing=true → 下一帧展开深色 + 底部 TextEdit 出现；**没 typing 时不会多画一个 TextEdit**。改布局时两者必须同步看，否则输入框位置/点击不匹配。
30. 输入框回车发送在 `ai_input`（`src/office/mod.rs` 约 L669-675）；曾漏改仍调旧 `ai_native::submit_text`，导致回车丢消息；已改 `dsh_sdk::prompt`。发送按钮两处（折叠态/展开态）也一样；**新增发送入口时务必只调 `dsh_sdk::prompt`，并且 `prompt` 返回 true 才清空 `ai.input`**。
31. `office.typing` 不是 AI 发送状态，而是工作台搜索/输入激活标志；`app.foreground_changed` 在 `office.typing && office.query.trim().is_empty()` 时会 `office_stop_typing()`。别把它当作 `running`。
32. `ai_native.messages` 是全局 `OnceLock<Mutex<NativeState>>`；测试间要 `*crate::ai_native::lock() = crate::ai_native::NativeState::new()` 重置；`#[cfg(test)]` 下 `draw_ai_native` 不调 `ensure_started`，所以 preview 测试不会起真内核；测试需 `--test-threads=1`（全局状态/窗口）。
33. `office_ui_tests::shot()` 需要 `DAOZAI_OFFICE_PREVIEW_DIR` 环境变量；不设就不出图；图在 `docs/ui/real-render/`。测试只验证 egui 绘制，不验证真实点击/真实内核（`cfg!(test)` 跳过）。
34. UI 是**手绘近似 DSH**，不是 DSH 原版 Web UI：字体是 egui 自带/系统字体，缺少 DSH 的图标/阴影/完整 Markdown/状态组件；用户可能仍觉得粗糙。已否决 WebView2 方案，别再擅自引入。若要更好看，只能继续在 egui 里按 DSH CSS 值打磨（`design-platform.css`、`InputBar.module.css`、`MessageItem.module.css`）。
35. 当前折叠/展开条件用 `messages.is_empty() && !self.office.typing && self.ai.input.is_empty()`；若第一条回复还没来（messages 仍空）但 typing 已被清除，可能又折叠回白底；`office.typing` 的生命周期要留意。发送后若 prompt 返回 true 但 `typing` 变 false 且 messages 仍空，可能闪回折叠态。
36. 顶部按钮：`office-ai-new`→`dsh_sdk::new_chat`；`office-ai-menu` 开关 `ai.menu_open`；`office-ai-tab-chat`/`office-ai-tab-trace` 切 `ai.ui_tab`；曾因为没有 `c.hit` 导致「上面的按键点不了」，新增可点文字一定要挂 hit。
37. 消息渲染只取最近 10 条、单行 `ai::one_line` 截断、30 字硬断行；长回复/多行/Markdown/代码块显示不完整。`ai-tab-long` 就是长消息的 preview。
38. `ai.rs` 旧 `State`/旧 `draw_ai` 6 agent 胶囊逻辑、旧 `ai_native` 的 submit/stop/new_chat 仍在代码里但已死；不要误调用。`draw_ai` 在 `tabs.rs` 约 L1115 之后是旧代码。
39. 旧 Pillow 设计稿/旧 docs 截图不是规范；真渲染图才是。
40. 尺寸/字号调整要小心重叠：曾把内容边距 10→24 后 `标准模式` 的 x 仍是 `x0+18+tw` 被标题压住；修成 `x0+32+tw`。改坐标后必须重新跑 `ai_tab_preview` 看 PNG。

### 12.4 测试 / 构建 / 环境

41. 默认 shell cwd 不是仓库；用绝对路径或 `Push-Location $r`；曾因相对路径 `src\dsh_view.rs` 写到默认 workspace 报错。
42. PowerShell 的 `$HOME` 是只读自动变量，不能赋值（用 `$env:USERPROFILE`）。
43. 在 PowerShell 里写 `python -c "..."` 带引号容易被打碎（曾出现 SyntaxError 或没改到文件）；改代码用临时 `.py` 文件 + `[IO.File]::WriteAllText(..., UTF8Encoding($false))`，或 `apply_patch`。
44. `Select-String`/`Get-Content` 默认编码问题：文件是 UTF-8 无 BOM；写回用 `New-Object System.Text.UTF8Encoding($false)`；`Get-Content -Encoding UTF8 -Raw`。
45. Cargo 在 DSH pwsh 沙箱下可运行；`cargo` 可能等待文件锁（另一个 cargo 正在跑时）；全量测试 17 分钟，别在前台等超时（可后台 job）；我们后台跑过 `pwsh-...`，结果要 `job_output` 取。
46. 构建要同时设 PATH 与 `CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER`、`CC_x86_64_pc_windows_gnu`；只设一个可能找错 gcc。
47. 改动后别忘了 commit/push；push 前可能其他会话动过 `main`（需 fetch/rebase 的情况本轮未遇到）。
48. 网络：`api.github.com` 无 token 返回 403（不是挂）；偶发 000 重试；`gh` 走代理 TLS 证书错（用 curl）；`uploads.github.com` 大文件必须限速 100k + max-time 900，不然 `http=100` 假挂/超时；`--max-time 180` 只传 16.6MB/47.7MB 会失败。
49. 上传后要验证：`GET /repos/.../releases/tags/<tag>` 看 `assets[].state=="uploaded"` 和大小；别只看 curl 退出 0（http=100/000 也可能 exit 0 若没 `-f`）。
50. `v0.6.80-yg.14` release 缺 exe（被 yg.15 取代）；`yg.15` 完整。`gh release upload` 走代理失败；不要 `--clobber` 破坏已 uploaded 的 yg.15。
51. `dsh_sdk::tests::sdk_smoke` 是 `#[ignore]`；普通 `cargo test` 不会跑它。跑它需要真实网络/Magpie（127.0.0.1:3425）+ 独立 dsh-home 凭据；它会把 smoke 会话写进独立 sessions 目录。
52. `cua` 的 API 在本机：`cua.getCapabilities/listApps/getState/getApp` 可用；`listApps` 看不到岛仔；`getApp(exe).getWindows()` 只能拿到「岛仔设置」窗口（拿不到无边框主岛）；window 对象没有 `getAccessibilityTree/getScreenshot/click` 方法（会 TypeError）；app 级 accessibility/keyboard 报不支持。所以不要承诺用 cua 点 UI 验证。
53. 远程/沙箱 `Get-Content` 大文件/二进制不要随便打印；凭据文件别 cat。`D:\agentsharememory\_secrets` 可读但不可复制到仓库/输出。

### 12.5 旧 WebView2 实验的坑（已撤，但知道可防误回退）

54. 加 `webview2-com` 后 exe 启动报「找不到 WebView2Loader.dll」——webview2-com-sys 带 Loader DLL 且链接 import lib；要复制 `x64\WebView2Loader.dll` 到 exe 同目录（本轮已删依赖，不需要了）。
55. `webview2-com 0.39.1` 用 windows 0.62 的 HWND，与主项目 windows 0.58 类型不兼容；需要 `windows62` alias 依赖（已删）。
56. `use webview2_com::*` 会导入它自己的 `Result<T>` 别名，和 `std::result::Result<(),String>` 冲突（已删）。
57. WebView2 的 `CreateCoreWebView2Environment`/`CreateCoreWebView2Controller` 的 handler 参数要 `&handler` 借用，不是 move（已删）。
58. 曾用 `FindWindowW("岛仔")` 找主窗、但 WebView2 实测没走到；如果重新做要解决 HWND/坐标 scale。**用户已否决此路线，不要主动复活。**
59. 用 Edge headless 截 DSH 原版：`msedge --headless=new --disable-gpu --hide-scrollbars --window-size=600,346 --screenshot=... url`；URL 带 token 可直接加载；产物 `dsh-web-original-600x346.png`（仅供参考）。

---

## 13. 症状 → 根因 → 处理（排错手册）

| 症状 | 先看哪里 / 根因 | 处理 |
|---|---|---|
| 进 AI 分栏白屏，只有一条输入框 | 这是**设计**：默认新对话折叠态（`draw_ai_native` 折叠条件）。点输入框/打字后变深色 | 正常；若要直接展开，改折叠条件/`office.typing` |
| 点顶部「对话/轨迹/＋新对话」没反应 | 没挂 `c.hit`；看 `draw_ai_native` 顶部 | 补 `c.hit(...).clicked()`；已有 id `office-ai-new/menu/tab-chat/tab-trace` |
| 回车发了没回复 / 消息丢 | 是否还在调 `ai_native::submit_text`（旧队列没人 poll）；或 `dsh_sdk::prompt` 返回 false（未 ready / stopped） | 确认 `ai_input` 调 `dsh_sdk::prompt`；UI 只在 true 时清空；查看 `%APPDATA%\Daozai\dsh-home\sessions` 有没有新会话；跑 `sdk_smoke` |
| 发送按钮点了没回复 | 同上；或者 `dsh_sdk` 没启动（DSH_INSTALL_DIR/路径/凭据） | 看 `dsh_sdk::start` 返回 Err；跑 `sdk_smoke`；查 `%APPDATA%\Daozai\dsh-home\profiles\daozai-sdk`、`settings.yaml.imported`、`.credentials.yaml`、Magpie 端口 3425 |
| `sdk_smoke` 一直 no text / 30s 超时 | 常见：旧 session 污染（用固定 daozai-ai）；stdout UTF-8 线程死；provider 缺凭据；等待不足 | 用新 sessionId；`read_until+from_utf8_lossy`；initialize provider=magpie；看 `assistant/attempt` 的 `finish.reason`；增加等待 |
| 日志 `MISSING_CREDENTIAL` / `no API key for provider route "deepseek-official"` | initialize 用了 deepseek-official，独立 home 没 key | 改 magpie + 复制 settings/credentials（见 §3.3） |
| warning `pending (waiting for service: agentPresets)` | 用了 sdk-minimal/sdk 模板 | 用 `sdk-preset` 重建 profile + 装 daozai-slim + 写 default patch |
| system prompt 是 coding agent 而不是岛仔小助手 | `agent-preset-registry.default` 还是 standard | 改 `%APPDATA%\Daozai\dsh-home\profiles\daozai-sdk\cordis.patch.yml` 的 `default: daozai-slim` |
| `sdk_smoke` 一直等不到 ready / 找不到 CLI | `DSH_INSTALL_DIR` 未设且兜底路径错 | 现在兜底是 `D:\app\dsh\resources\app\dsh\node_modules\@deepseek-ai\dsh`；确认 `lib\bin.js` 存在、`C:\Program Files\nodejs\node.exe` 存在 |
| `stop` 后界面还显示运行中 / 又自动跑起来 | 旧代码 stop 没清 running 且 ensure_started 每帧重启；或当前还有 `stopped` bug | 看 `dsh_sdk::stop` 设置 `stopped=true` 和 `state.running=false`；`ensure_started` 检查 stopped；检查是否调用旧 `ai_native::stop` |
| 发完消息输入框被清空但无回复 | prompt 返回 false 时 UI 曾仍 clear；已修为仅 true 时 clear | 看两处 send_hit 和 `ai_input`；如还有清空点，搜索 `ai.input.clear()` |
| UI 折叠态/展开态布局重叠（如标准模式压标题） | 改了边距但没同步 x 坐标 | 跑 `office_ui_tests::ai_tab_preview` 看 `docs/ui/real-render/ai-tab-*.png`，按图调 |
| 真机画面不显示最新版 | 没有重新部署/没重启；或看的是旧进程 | 杀 `daozai` → copy release exe 到 `D:\tools\daozai-dev\daozai.exe` → 起；核 SHA256；确认 `Get-Process daozai` 启动时间 |
| 进程一堆、杀不干净 | DSH `--mcp` 子进程/多个旧 daozai；`Get-Process daozai` 全杀后重试 copy | 部署脚本循环 12 次重试复制 |
| 大 release exe 上传卡 `http=100`/000 | 代理速度慢，超时截断；或用了 gh CLI TLS 错 | curl `--ssl-no-revoke -x 127.0.0.1:7890 --limit-rate 100k --max-time 900 --data-binary`；别用 gh release upload；传完 API 核 assets |
| Release 只有 rpk 没 exe | yg14 历史坑：上传超时；当前 yg15 完整 | 看 `GET releases/tags/v0.6.80-yg.15` assets=2；不要用 yg14 |
| 电脑重启/换机后 AI 没反应 | `%APPDATA%\Daozai\dsh-home` 不在仓库 | 按 §3.3 重建独立 home + settings/credentials |
| `cargo` 报 linker/cc 找不到 | PATH/linker env 没设全 | 用 §2.1 四个 env 全设 |
| PowerShell 报 `Cannot overwrite variable HOME` | `$HOME` 只读 | 用 `$env:USERPROFILE`/`$env:APPDATA` |
| 用 cua 点不了/截不到岛仔主窗 | cua 本机 API 限制（见 §12.4 #52） | 不要耗；让用户点，或改真渲染/单测；不要用脚本伪造输入 |

---

## 14. 重新验收 / 复现清单（新 Agent 或用户验收时）

1. **静态核对**：`git status` 干净；`git log --oneline -3` 有 `09f52fd` 和 HANDOFF 提交；`git describe --tags --abbrev=0` = `v0.6.80-yg.15`。
2. **二进制核对**：`Get-FileHash D:\tools\daozai-dev\daozai.exe` 与 `target\x86_64-pc-windows-gnu\release\daozai.exe` 一致；当前预期 `BD1648BF...`。
3. **Release 核对**：`GET https://api.github.com/repos/shenglihalisen/xiaotang-daozai/releases/tags/v0.6.80-yg.15` → `assets` 包含 exe（47,764,480 B, uploaded）+ rpk（35,971 B, uploaded）。
4. **单元/定向**：`cargo check`；`ai_native` 11；`plugin_notice` 15；`office_ui_tests::ai_tab_preview` 4；`--ignored dsh_sdk::tests::sdk_smoke --nocapture` 1（真实 Magpie）。
5. **真实 UI（人工）**：打开工作台→AI 助手→应看到白底单输入框；点击输入→深色展开+底部输入框；输入一句→Enter/点击发送→（约 8~15s）应出现回复；运行中底部蓝色按钮显示白方块（stop）；点 stop 停止；点顶部「＋新对话」回白底单输入框。此步本轮**未由 Agent 亲自点过**（cua 限制），请新 Agent 验证或让用户确认。
6. **进程核对**：进入 AI 分栏后应出现 `node.exe ... --profile daozai-sdk` 子进程；关闭/stop 后应清理（若孤儿 node，见 §12.2 #25）。
7. **回滚**：若要回滚代码：`git revert <commit>` 或 checkout 上一个 tag；部署回退 copy 旧 exe（yg.13 完整，yg.15 完整）；release 不要删除历史。若要回滚 profile：`daozai-sdk` 的 `cordis.patch.yml` 备份后再改。

---

## 15. 本轮会话时间线（便于理解为什么有这些遗留）

1. 2026-12-27：DSH 原生桥接（`@daozai/deepseek-harness` 插件 + `ai_native.rs`）→ `daozai-slim` preset → 旧自研 AI UI 被嫌丑。
2. 用户：「你这个界面也还是抄 dsh 的 ui 吧」→ 查 DSH `design-platform.css` token，改 egui 配色为 DSH 暗色 token（commit b78b946）。
3. 用户发 DSH 对话页截图：「我想要这个样子的…直接抄过来」→ egui 手绘 DSH 布局（commit 65119dd），但按键没 hit。
4. 用户：「上面的按键点不了」→ 加 `c.hit`、`ui_tab`（5d0a25b）。
5. 用户：「为什么看上去一股廉价粗糙感」→ 调 spacing/行距/边距（2d15ef7）；一度把标准模式压住，修复。
6. 用户：「把他独立出来，不要和 dsh 共用一个内核」→ 建独立 `%APPDATA%\Daozai\dsh-home`、daozai-sdk profile（多轮从 sdk-minimal→sdk→sdk-preset 调试）、`dsh_sdk.rs`；期间试过 WebView2 原版 UI（用户要求「一模一样」）并跑通 dsh web，但用户说「我想要原生的，不要套壳的」→ 全撤 WebView2（42fc223），回原生 egui。
7. 用户：「进来就是默认新对话…只显示一条对话框，在输入东西之后再展开，然后变成黑色的」→ 折叠白底单输入框/深色展开（ce90a58，v0.6.80-yg.11）。
8. 继续调通独立 SDK：provider=magpie、settings/credentials 复制、session id 换新、smoke 通过（c6dafdc、eeea0bb）；发 yg.13。
9. 用户：「全部查一下」→ 审计出 4 个 bug（Enter 旧 submit_text、发送失败清空、DSH_INSTALL_DIR 兜底路径、stop 自动重启）并修（87e0ea7）；全量 2195 passed（修复前 HEAD）；发 yg.14（当时 exe 上传因代理慢缺失）。
10. 用户：「继续」→ 加 ensure_started 3s 节流、删 dsh_web（09f52fd）；重编发 yg.15；用 `--limit-rate 100k --max-time 900` 成功补传 exe + rpk，部署；现 HEAD 为 HANDOFF 文档提交 e1dab73（后又有本详细版提交）。
11. 用户：「全部做一下工作交接…」→ 本 HANDOFF.md 初版（e1dab73），随后按「越详细越好」补写本附录（§11-§15）。

> 文档最后更新：2026-12-28 23:14（Asia/Shanghai）。如果之后有提交，以 `git log` 和 `HANDOFF.md` 的最新内容为准；功能最后提交仍是 `09f52fd`（`v0.6.80-yg.15`）。

---

## 16. 2026-12-28 晚 · 接手后的修复（v0.6.80-yg.16）

小蛋糕说「他做完了，你继续做」后，按 §7 遗留清单修了 5 条可代码落地的问题，全在 `src/dsh_sdk.rs` + `src/office/tabs.rs`：

| 修复 | 做法 |
|---|---|
| 回复不主动重绘（§7#6） | `attach_ctx(ctx)`：`draw_ai_native` 每帧登记 egui Context；reader 收到 event/status/ready 后 `request_repaint()` |
| 内核失败/退出没提示（§7#3） | `status_line()` 返回一行原因（起不来的报错 / 意外退出 / 启动超 12s）；空态输入框下方、展开态输入卡上方用红字显示 |
| `stop` 后第一次发送要再点一次（§7#4） | `prompt()` 把消息放入 `pending_prompt` 并返回 true；`stop` 分支顺手重启；`initialize` 结果一到由 reader 补发。**启动期（initialize 4~5s）发的第一句也不再丢** |
| `new_chat` 后旧会话事件混入（§7#5） | `session.event` / `session.status` 只在 `session_id` 与当前一致时接受；旧 turn 的迟到事件丢弃 |
| 旧 reader 覆盖新子进程状态（新发现） | `State.generation` 每次 spawn 递增；旧 reader 退出只在自己仍是当前代时才写 `ready/started_at` |
| 卡死自愈（新发现） | `ensure_started`：子进程活着但 `!ready && started_at>25s` → 杀掉重来（initialize 正常 4~5s） |
| cwd（§7#7） | `default_cwd()` 优先 `%USERPROFILE%`（开机自启 cwd 可能是 System32），不在时退回 current_dir |

测试：
- 新增 `sdk_prompt_during_startup_is_queued`、`sdk_prompt_after_stop_restarts_and_sends`（`#[ignore]`，需 node + 独立 DSH_HOME，实测通过）
- 新增 2 个纯单测（空文本拒绝、`status_line` 只在异常时给提示）
- 定向：`dsh_sdk` 2+3 passed、`ai_native` 11、`plugin_notice` 15、`ai_tab_preview` 4；真渲染图 `docs/ui/real-render/*.png` 已重导（无视觉差异）
- 全量：**2195 passed / 0 failed / 161 ignored**（1736s，机器当时较忙）

这轮之后的权威：tag `v0.6.80-yg.16`（exe + rpk 两资产）。本条以上各节（尤其 §0 的 yg.15 描述）为接手前状态。

---

## 17. 2026-12-29 凌晨 · 遗留项核对与收尾（v0.6.80-yg.17）

### 口径纠正（重要）

yg.16 交付时误把 2026-12-06 旧交接包的待办表当成当前遗留项，与 12/06→12/29 的代码及本机状态不符。核对结果：

- **Outlook OAuth**：`src/mail_oauth.rs` 内置公共 `DEFAULT_CLIENT_ID`，`1bd70a5` 补齐微软邮箱入口与续期；`mail-accounts.json` 已启用 `zhou2360776011@outlook.com`（provider `microsoft`），凭据管理器有 3 条 `Daozai.Outlook`。**已授权落库，不再缺 client_id**；`docs/mail-oauth-plan.md` 顶注已更正。
- **手表**：代码已演进到 `0.1.17`（六页、自绘 QWERTY 键盘、审批卡详情、固定 IP `192.168.5.200→250`、电量上报）；`a1c114c` 令牌持久化 `watch-token.txt`（已存在），`watch_bridge=1`、`watch_battery=1`。旧配对码 `246810` 已非当前机制。
- **快捷写信**：`mail_compose=1`，草稿 `to`/`subject` 仍空 → 仍未真机发信。
- **侧边展开面板竖排**：本机 `dock=bottom`，§7 已无此项，不再是当前方向遗留。

### 本轮按 §7 真实清单落地

| 项 | 做法 |
|---|---|
| §7#1 真机 UI 端到端没点过 | 加 `dsh_sdk::test_intercept`（仅 `cfg(test)`）与 `office_ui_tests::ai_tab_enter_and_buttons_reach_dsh_sdk`：真 egui 事件跑通「空态点击 → 输入 → 回车 → 发送键 → 停止 → 新对话」。**测出真 bug**：`ai_input` 只认 `response.lost_focus() && key_pressed(Enter)`，回车不发送；改为 `has_focus() \|\| lost_focus()` + 避开 IME 候选态，并发送后 `request_focus()` |
| §7#3 独立 DSH_HOME 仅本机 | 新增 `docs/dsh-home-setup.md`（中英双语）：重建步骤、`sdk-preset` 必要性、`package.json` 绝对路径 link 坑、最小 `cordis.patch.yml` 模板、凭据安全迁移与 smoke 验收；全程不含密钥 |
| §7#9 旧死代码与过期文档 | 删 `draw_ai` 中 `return;` 后 132 行不可达旧绘制；`src/ai.rs` 精简为 UI 状态 + `clip`/`one_line`（删旧 6-agent 后端 220 行）；7 份历史方案文档加「已过时，以 HANDOFF.md 为准」顶注；`Cargo.lock` 无 webview 残留 |
| §7#10 yg.14 Release 缺 exe | 在 yg.14 release notes 标注资产缺失、请改用 yg.15+（不伪造历史 exe） |

### 验证

- `cargo check --features record --lib`：0 errors
- 定向：`ai_tab_enter_and_buttons_reach_dsh_sdk` 1 passed（修前失败，修后通过）
- 全量：**2195 passed / 0 failed / 161 ignored**（1439.51s）
- `office_ui_tests::ai_tab_preview` 真渲染图已重导（4 passed）
- 真内核 3 个 ignored 测试全过（`sdk_smoke` 得 `text(6字)`、启动期排队、stop 后重启补发）。期间发现 Magpie 网关偶发慢响应 >30s 导致 smoke 误报，把 `wait_text` / `sdk_smoke` 等待窗口 30s→90s 后稳定通过；内核事件流实测 `assistant/message` 结构未变

这轮之后的权威：tag `v0.6.80-yg.17`（exe + rpk 两资产）。§7 剩余真机动作：用户装 `0.1.17` rpk 配对验证、快捷写信真发一封、AI 分栏在真实窗口手动点验、UI 视觉如仍嫌丑继续打磨 egui 版式。

---

## 18. 2026-12-30 · AI 分栏停止按钮与状态行（v0.6.80-yg.18）

- **停止按钮可见可点**：`draw_ai_native` 底部输入卡的主按钮随 `running` 切换语义与 id（`office-ai-stop` / `office-ai-send`）。此前运行中白方块画在圆圈上，但点击归 `office-ai-send`（发空文本无效），`office-ai-stop` 是 `right-70` 处不可见的 30×32 热区。
- **运行耗时真实**：删掉硬编码「用时 12分30秒」；`ai::State::turn_started` 记录当前 turn 起始，显示 `M分S秒`，不 running 时清空。
- **输入卡清理**：删右侧旧语音占位「麦」；模型标签右对齐改到 `right-42`，不再与主按钮挤在一起。
- **真窗口探测**：岛仔窗口可枚举（类 `Window Class` 标题「岛仔」、分层显示窗 `DaozaiLayeredDisplay`）；`SetCursorPos` 悬停能展开（386,360–1474,816）离开能收回（561,782–976,816）。但 GDI `ImageGrab` 与 `PrintWindow(PW_RENDERFULLCONTENT)` 对分层 GPU 窗口只得到白图/全 0，无法截图定位界面，因此没做盲点点击。
- 验证：`office_ui_tests::ai_tab` 5 passed（含运行中点主圆圈走 `stop` 的断言）；真渲染图 `docs/ui/real-render/ai-tab-*.png` 已重导；全量 2195 passed / 0 failed / 161 ignored。

这轮之后的权威：tag `v0.6.80-yg.18`（exe + rpk 两资产）。

---

## 19. 2026-12-30 · 合并上游 v0.6.81 + AI 分栏视觉对齐（v0.6.81-yg.1）

### 合并上游 v0.6.81（commit `ee703d7`）

upstream 43 commits / 75 files（+3069 / −472）。冲突 4 文件 6 处，原则「保留 fork 定制 + 引入上游」：

| 文件 | 冲突 | 解决 |
|---|---|---|
| `CHANGELOG.md` | fork 未发布段 vs v0.6.81 段 | 两段都留，fork 段在前 |
| `README.md` | Windows 徽章 / License 徽章 | Windows 文案用上游「10 / 11 x64」；License 保留 GPLNC-1.0（`LICENSE` 实为 GPLNC-1.0） |
| `src/app.rs` ×3 | 初始化字段；悬停/展开主循环；`animated_surface` | ① 补 `qq_order` 并保留 fork 的 `alert_rate/dnd_*`；② 用上游 `hover_opened/hover_enabled` 逻辑，`morph` 调用补 `env.cursor`（fork 签名带 cursor）；③ 取上游（lens/material 判断已在下方 cfg 分支） |
| `src/model.rs` | `Settings::default()` | 保留 fork 16 个字段 + 14 页数组 + `expand_speed: Gentle`（`ui_tests` 有断言），补 `hover_switch_pages: false` |

- 静态核对：`morph` 唯一调用带 `env.cursor`、`hover_navigation` 模块已接线、`hover_switch_pages` 全链路（结构体/读写/设置项/6 处调用）、Default 字段齐全；`cargo check` 0 error。
- 版本号由上游改为 `0.6.81`（`Cargo.toml` / `app.rc`）；`docs/next-release-notes.txt` 被上游覆盖为 v0.6.81 说明。
- 上游亮点：悬停切页（默认关）、QQ/微信多开识别 5 项、重绘/内存/材质性能优化约 10 项、DX12 超时保护与落雪修复、Any Listen/BillyPro 媒体兼容、电量漏读保留、24 点提醒跨日、天气代理修正、插件集市缓存释放、Sub2API/豆包额度。

### AI 分栏视觉对齐 A 方案（`draw_ai_native`）

- **颜色**：底 `theme::CARD`(22,22,24)、输入卡 `theme::BTN`(40,40,43)、描边 `white_alpha(14)`、主文字 `WHITE`、次要 `GRAY`/`DIM`、强调 `Tab::Ai` 的 `rgb(122,137,255)`、运行状态 `LINK_SOFT`、错误 `WARN`(255,122,110)。
- **圆角**：整页 12→14；输入卡 18→14；空态输入框 22→16（白底保留，描边 `#E3E5EA`）。
- **留白**：左内边距 24→20；工具栏行高 53→48（标题中心 y0+16、页签 y0+36、分隔线 y0+48、正文 y0+56）；输入卡高 86→80（`body.bottom()-80`，内容 y 重排），`ai_input` rect 同步 `-80+10`。
- **字号**：标题 16→15 Semibold；消息正文 14→13.5（行步 24→23）；状态/轨迹 11.5→11；输入框 15→14（与占位一致）。
- **按钮**：主按钮/页签选中/「＋ 新对话」用 accent（蓝紫）；输入卡加号圆底 `BTN_HOVER`；模型标签右对齐 `right-42`。
- 测试：`ai_tab_enter_and_buttons_reach_dsh_sdk` 坐标同步（`cy=bottom-80`、主按钮 `cy+60`）；`office_ui_tests::ai_tab` 5 passed；真渲染图 `docs/ui/real-render/ai-tab-*.png` 已重导。
- 全量：**2234 passed / 0 failed / 161 ignored**（2655.06s）

这轮之后的权威：tag `v0.6.81-yg.1`（exe + rpk 两资产）。

---

## 20. 2026-12-31 · AI 分栏多行保留与滚动（v0.6.81-yg.2）

- **多行回复不再压成一行**：正文按原始 `\n` 拆行，每行按面板宽度折行（`per_line = (right - x0 - 44) / 13.5`，至少 16 字）；空行保留为空隙；对话不再只取最后 10 条。
- **滚动**：复用工作台统一机制（`office.first` / `office.scroll_max` / `office_scrollbar`），右侧细滚动条与岛仔其他列表一致。
  - 默认贴底跟随：`!ai.scrolled_up` 时每帧 `office.first = usize::MAX`，由 `office_scrollbar` clamp 到 `scroll_max`；
  - 用户向上滚（`office.first < ai.last_first`）→ `ai.scrolled_up = true` 暂停跟随；滚回底部自动恢复；
  - `office.first` / `office.scroll_max` 改为 `pub(crate)` 供 AI 分栏与测试读取。
- `ai::State` 新增 `scrolled_up`、`last_first`。
- 测试：新增 `ai_tab_multiline_reply_keeps_lines_and_scrolls`（多行各自成行、超屏后 `scroll_max>0` 且默认贴底、上滚不被拉回并显示首行）；`office_ui_tests::ai_tab` 6 passed；真渲染图重导（`ai-tab-long.png` 可见更宽折行 + 右侧滚动条）。
- 全量：**2235 passed / 0 failed / 161 ignored**（3652.95s）

---

## 21. 2026-12-31 · AI 分栏疏朗化 A 方案（v0.6.81-yg.3）

小蛋糕反馈布局拥挤；给出 A（精简 + 放宽）/ B（只调间距）两版 SVG 对比后选定 A：

- **去掉「标准模式」标签**；「＋ 新对话」右对齐 `right-50`、「···」`right-12`，点击区同步（new `right-114..48`、menu `right-36..6`）。
- **去掉页签尾部「···」**；「对话」`x0+20`、「轨迹」`x0+78`（间距 20→32）；下划线 `y0+53`、分隔线 `y0+58`。
- **纵向节奏**：标题中心 `y0+18`；正文起点 `y0+68`；`feed_bottom = body.bottom() - 114`（状态行中心 `feed_bottom+6`，其底到输入卡顶留 14px）。
- **行距**：正文 25、消息间空隙 11、工具结果 20、说明/工具 22。
- **输入卡**：88 高、圆角 16；占位中心 `cy+24`；工具行中心 `cy+64`（＋圆 / 权限 / 模型 / 主按钮）；模型标签缩短为 `DeepSeek V4.1 Flash`；`ai_input` rect y = `body.bottom()-88+13`。
- 测试坐标同步（`cy = bottom-88`、主按钮 `cy+64`）；`office_ui_tests::ai_tab` 6 passed；真渲染图重导。
- 首轮全量有 1 处偶发失败：`performance_keeps_sampling_across_hidden_and_open_views` 在机器忙时 3.4s 内只采到 <3 个样本 → panic 毒掉 `ENV_LOCK` → 26 个 `settings_search_*` 连锁失败（单独复跑通过）。修复：该测试改为「每 200ms 出帧、等到 ≥3 个样本（上限 8s）」；`settings_redesign_ui_tests.rs` 28 处 `ENV_LOCK.lock().unwrap()` 改 `unwrap_or_else(|e| e.into_inner())` 防毒锁连锁。
- 全量：**2235 passed / 0 failed / 161 ignored**（2750.55s）。

---

## 22. 2027-01-02 · 合并上游 v0.6.83 + 微软邮箱改走上游浏览器授权 / Graph（v0.6.83-yg.1）

上游 63 提交（v0.6.82 + v0.6.83），191 文件 +33791 / -1210；`Cargo.toml` / `app.rc` 随上游 → `0.6.83`。冲突 6 文件 12 处，按小蛋糕选的 **B 方案**（微软邮箱改用上游浏览器授权 + Graph 收信，移除 fork 的 `mail_oauth` 入口与设置项）解决：

**冲突解决**

| 文件 | 处理 |
|---|---|
| `README.md` ×2 | 取上游（微软浏览器授权说明 + 表格「微软邮箱」行） |
| `src/ui_tests.rs` ×2 | 取上游（`mail_microsoft_settings_offers_browser_login_without_password` 与「使用 Microsoft 登录 / 客户端 ID」断言） |
| `CHANGELOG.md` | fork「未发布」段 + 上游 v0.6.83 / v0.6.82 段都留；fork 段剔掉 3 条 fork OAuth 条目并加一行「已改用上游浏览器授权 + Graph」说明 |
| `src/mail.rs` ×4 | 常量取上游 `MICROSOFT_LOGIN_HINT`（删 `MICROSOFT_UNSUPPORTED`）；`Provider::Microsoft` label 保留 fork 的 `tr!`；英文 `hint()` 取上游（引导 Microsoft 登录）；测试断言取上游（`Microsoft 登录` + `credential_key != key`） |
| `src/model.rs` ×2 | 保留 fork 14 页数组与 `expand_speed: Gentle`；补上游 `resident_only: [bool; 2]` 与 11 个新字段（`bright_strip`、`hide_page_dots`、`bluetooth_resident_low_only`、`bluetooth_resident_limit`、`lyrics_translation`、`fullscreen_strip`、`office_event_progress`、`water_banner_seconds`、`water_badge_records`、`clipboard_copy_tip`、`resident_only`） |
| `src/side_dock.rs` | 保留 fork 手表电量行 + 用上游 `performance_visible_metrics()` |

**移除 fork mail_oauth（B 方案）**

- `Settings`：删 `outlook_client_id`、`outlook_oauth_accounts`（字段 / Default / settings.txt 读写）。
- `src/extras.rs`：删设置页「Outlook / Microsoft」OAuth 区块（应用 ID + 登录按钮）；删添加邮箱表单里 microsoft 的 fork 登录按钮区（保留上游 `microsoft_mail_login`）；删账号列表测试的 `oauth_account()` 分支（两处）。
- `src/app.rs`：删 `MailState.outlook_login` 字段与每帧收结果的回调块（原自动添加账号/写名单）。
- `src/mail.rs`：删 `Account::oauth_account()`；`endpoint()` 改回上游（`requires_microsoft_oauth()` → 一律 `Err(hint)`）；`login_session` 4 参改回 3 参、删 `XOAuth2`；`connect` 调用同步；`net::credential` 改为 `secrets::load(&account.credential_key())`。
- 删 `src/mail_oauth.rs`、`examples/outlook_login.rs`、`examples/outlook_diag.rs`；`lib.rs` 去掉 `pub mod mail_oauth;`；删 `module_mail_tests` 的 `oauth_account_does_not_demand_an_app_password`。
- `docs/mail-oauth-plan.md` 顶部加「已废弃（2027-01-02）」说明。
- 上游新增测试残留 13 页数组：`ui_tests.rs` `visible_pages=[false;13]` → `[false;14]`（fork 14 页）。

**验证**：`cargo check --features record --lib` 0 error；定向 `mail` **164 passed / 0 failed / 9 ignored**（57.86s）。
- 全量首跑 2322 passed / 2 failed / 163 ignored，两个失败均为上游新测试与 fork 定制的出入（非 B 方案破坏）：
  - `fullscreen_strip_is_optional_and_yields_to_game_protection`：测试把 `Settings::load()` 默认值加载回来（fork 默认 `expand_speed=gentle`，H::new 原本设 standard 被覆盖）→ 0.7s 内没展开；修法：测试写入的 `settings.txt` 加一行 `expand_speed=standard`。
  - `page_management_resident_switches_follow_their_modules`：关闭「时光岛」会收起其上方快捷入口设置区，页面管理列表整体上移 44px，第二次点击旧坐标落空；修法：关闭后重新取开关 rect 再点。
  - 另：上游新测试残留 13 页数组 `ui_tests.rs:6157` `visible_pages=[false;13]` → `14`。
- 复跑全量：**2324 passed / 0 failed / 163 ignored**（1163.15s）。
