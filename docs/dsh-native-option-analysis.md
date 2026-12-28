# 两种接入形态对比：全量 DSH 直连 vs 精简内嵌 DSH「小 agent」

> ⚠️ **历史选型文档，已过时。当前结论见仓库根 `HANDOFF.md` §5：原生 egui + 独立 `daozai-sdk` 内核，已否决 WebView2 套壳。**
>
> 2026-12-27。接 [dsh-native-integration-plan.md](./dsh-native-integration-plan.md) 的「待拍板 3」。
> 小蛋糕的问题：**「直接放一个能调用 dsh 的」 vs 「把小 agent 变成精简过的、内嵌的 dsh」——区别和效果？**

## 0. 先说结论

- 两者**不是两套系统**：都走同一个 DSH `sessionController`，同一个 session 表、同一套事件流/渲染/历史；差别只是 **agent preset（工具+系统提示）不同**、以及 UI 把它摆在哪儿。
- 「直接放一个能调用 DSH 的」= AI 分栏里放一个**全量 DSH** 的入口/会话：`standard`（或用户自己的预设）一样的能力——bash、文件读写、job、skill、plan、goal……
- 「小 agent 变成精简 DSH」= 给 DSH 注册一个**自定义 agent preset**（比如 `daozai-slim`）：只挂 `@deepseek-ai/dsh-persona` + `@deepseek-ai/dsh-time-context` + 一个 daozai MCP（`daozai.exe --mcp`）来的白名单小工具，**不挂 bash / fs / 网络 / skill**。它仍是 DSH：同一个 loop、同一个 session、同一种流式。
- 我的建议：**两个都要，但做成上下层**。默认的「小 agent」= 精简 DSH preset（快、轻、只做小活）；另留一个不显眼的「完整 DSH →」入口（或"转完整 DSH"）给大活。不要只放一个全量 DSH 当默认。

## 1. 对比表

| 维度 | A. 全量 DSH 直连 | B. 精简内嵌 DSH 小 agent |
|---|---|---|
| 本质 | 岛仔当 DSH 的第二个前端，默认给 `standard`/`chat` preset 的 session | 岛仔注册一个自定义 agent preset → 只用白名单工具的「小号 DSH」 |
| 会什么 | 全部：bash/pwsh、文件读写搜索、job、schedule、skill、plan、goal、subagent、compaction… | 只你会给的几个：add_todo / list_todos / list_calendar / focus_timer / find_files / read_text_file / open_page… |
| 上下文 / token 成本 | 大：完整 system prompt + 二三十个工具 schema + 动辄长上下文 | 小：persona 几句话 + ≤10 个工具 schema；一轮通常 1–2 次调用 |
| 响应速度（观感） | 首 token 可能慢（先加载大 prompt/工具集），重活本来就慢 | 首 token 快很多；「建日程/找东西」基本一句话一两个 step 完 |
| 自动化的坑 | 能力强但误操作面大：它真会改文件/跑命令 | 干不了就明说，**不会**误改文件；坏处是大活需要你转完整 DSH |
| 安全 / 权限 | 全靠 DSH 自己的审批规则（默认问） | 工具白名单=天然沙箱；权限问题小得多（我们现有「权限位」的诉求 = 这个） |
| 记忆 / 历史 | DSH 原生 session 列表里能看到（和你平时 DSH 的会话同一份） | 也是 DSH session（有 agentPreset 字段），也能在 DSH 里看到；只是它的工具集很窄 |
| 实现 | 就是上一份方案 N0–N4：插件桥 + `sessionController` + 事件流 + UI | 同一套前端，**再加**一个 bundle：一个 `@deepseek-ai/dsh-agent-preset` 声明（`id: daozai-slim`）+ MCP client 指到 `daozai.exe --mcp`；不用改 DSH 源码 |
| 维护 | DSH 升级跟着变 | DSH 升级 + preset 菜单/包名变要跟；但是一个约 30 行的 patch 文件 |
| 适合 | 写代码、改仓库、跑命令、大活 | 日常 90%：提醒、日程、找文件、开页面、专注计时 |

注：DSH 自带的 `minimal` 预设**不是**小助手——它仍挂 fs 读图、终端、compaction 等（`minimal.patch.yml` 3.7KB）。要的是自己写一个 `daozai-slim`，不是直接用 minimal。

## 2. 「精简 DSH」怎么做（不用改 DSH 源码）

DSH 的 agent preset 就是一个 bundle patch 里的 `@deepseek-ai/dsh-agent-preset` 声明（参考 `.../dsh-doc/references/compositions.md`）。新建一个本地 bundle（比如 `plugin-manager → install_bundle`）：

`daozai-slim/cordis.patch.yml`（示意）：
```yaml
- insert:
    - id: preset-daozai-slim
      name: '@deepseek-ai/dsh-agent-preset'
      config:
        id: daozai-slim
        name: 岛仔小助手
        description: 只做岛仔小活（待办、日程、找文件）
        order: 0
        plugins:
          - id: persona
            name: '@deepseek-ai/dsh-persona'
            config: { prefix: "你是岛仔的小助手，只做待办、日程、找文件。回答简短。" }
          - id: time-context
            name: '@deepseek-ai/dsh-time-context'
          - id: tool-registry-native
            name: '@deepseek-ai/dsh-tool-registry-native'
            config: { allow: [add_todo, list_todos, list_calendar, focus_timer, find_files, read_text_file] }
          - id: daozai-mcp
            name: '@deepseek-ai/dsh-mcp-client'
            config: { command: 'D:\\tools\\daozai-dev\\daozai.exe', args: ['--mcp'] }
          - id: compaction
            name: cordis:group
            group: true
            config: [{ id: compaction-basic, name: '@deepseek-ai/dsh-compaction-basic' }]
```
（字段名按当前 0.3.0-rc.5 的 dsh-mcp-client 配置 schema 再校一次；核心是 **只挂白名单工具，绝不挂 tool-bash / tool-fs / tool-skill / jobs**。）

- 创建新会话时：`sessionController.create({ cwd, agentPreset: 'daozai-slim' })` → 就是「小 agent」。
- 其它任何会话/默认 `standard` = 「完整 DSH」。
- 上一份方案的 `sessionController.list` 行带 `agentPreset`，可以在 UI 上区分小助手会话 vs 完整 DSH 会话。

## 3. 如果只选一个，会怎样

**只放全量 DSH**：
- 好处：实现最省（N0-N4 就完事）、能力最全、只有一套会话列表。
- 坏处：聊天框会变成「什么都能干」的大管家——用户想问「明天几点开会」，它也许顺手读你硬盘/跑命令；小活也背着大 system prompt，慢且贵；权限面大；「小 agent」的轻快感没了。

**只做精简 DSH**：
- 好处：所有场景走 slim，快、干净、安全；实现和全量其实只多一个 preset。
- 坏处：碰到「帮我看下这个仓库/改代码」只能拒绝；用户要切回完整 DSH 时没有入口（除非另开 DSH app）。「全部能力」的体验断路。

**所以推荐「精简默认 + 完整 DSH 兜底」**：
- Workbench AI 分栏默认 = 小 agent（daozai-slim）。
- 输入框旁/空状态一行：「要干大活？→ 打开完整 DSH」：点一下用 `agentPreset: 'standard'` 新建一个 session（把刚才的话带过去）；或者 session 列表里，完整 DSH 的会话照常能点开继续。
- 判断升级话术（不自动）：小助手回复可说「这个我做不了，要我转完整 DSH 吗？」→ 按钮调 create standard。
- 这样两条路共用前端/事件流/历史 = **一份代码**；差别只在一个 preset 的插件清单。

## 4. 效果预期（用户侧）

- 「明天下午3点提醒我开会」→ 小 agent：1–2 个 step，只调 `add_todo`，答「已添加」，~1秒级；全量 DSH：要先 load 一堆工具、可能多步规划，慢、贵、可能多问两句。
- 「找一下 watch 的方案文档」→ 小 agent：`find_files` → 列表；快。
- 「把 daozai 的 AI 分栏改回去」→ 小 agent：礼貌拒「我只会做小活」→ 一键转完整 DSH。
- 长文档回复：两者都走 DSH `follow` 的事件块，**不再有 52 字截断/长度溢出**（上一版自研 UI 的毛病直接消失）。
- 会话历史：两种都在 DSH 自己的会话列表里，重启后还在；不再有自存 `ai.json` 小本子。

## 5. 建议拍板

1. **默认小 agent = `daozai-slim` preset（精简 DSH）**，全量 DSH 做「打开完整 DSH」兜底入口 —— 推荐。
2. 小 agent 工具白名单：先 `add_todo / list_todos / list_calendar / focus_timer / find_files / read_text_file`。
3. 升级入口叫「转完整 DSH」（新建 `standard` preset session，带原话）。
4. 之前自研 `ai.rs`（自调模型/CLI）全部删。

（依据：DSH 0.3.0-rc.5 `dsh-web-app/presets/{minimal,chat,standard,ptc}.patch.yml`，`dsh-doc/references/compositions.md`，`dsh-api-session-controller` README 的 `agentPreset`/`sessionController.create`。）
