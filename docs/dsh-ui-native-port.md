# DSH UI 完全移植（不再 egui 重画）

> ⚠️ **已废弃（用户否决）。最终状态请看仓库根 `HANDOFF.md`。** 小蛋糕后来明确「我想要原生的，不要套壳的」→ WebView2 / dsh_web / dsh_view 方案全部撤回，当前是原生 egui 的 DSH 风格 UI（`src/office/tabs.rs::draw_ai_native`）。

> 2026-12-27。「你的这个做的好难看啊，就不能完全移植过去吗，像 dsh 的一样不行吗」

## 决定

停止用 egui `draw_ai_native` 手工模仿 DSH 的界面（画的再对也是山寨）。**直接嵌 DSH 自己的 Web UI**：

1. 岛仔的**独立 DSH 内核**（docs/dsh-isolated-kernel-plan.md）：`%APPDATA%\Daozai\dsh-home` 的 `daozai` profile 起 `dsh-web-app`，只绑定 `127.0.0.1:<临时端口>`，只服务这一个新的空 session store。
2. 岛仔 AI 分栏用 Windows 自带 **WebView2** 控件（`webview2-com` / `WebView2Loader.dll`，系统装 Edge 即有）铺满该分栏，加载 `http://127.0.0.1:<port>` 的 DSH Web UI 原页面——**原版字体/间距/组件/动效全部照搬，无 egui 重画**。
3. 原 `draw_ai_native` 改为只负责占位 + 显示 WebView 区域（不再画字）。窗口尺寸正好是 workbench body（约 600×346）。
4. WebView 与内核同一生命周期：进 AI 分栏启动，退出岛仔 kill 内核 + 关 WebView。
5. Web UI 的 session/模型/设置全部是岛仔自己的独立 profile 的（不共享主 DSH），所以「自己的一套 DSH 原样 UI」。

## 落地顺序

- W0（做）：`src/dsh_kernel.rs` 起独立 DSH 内核 + dsh-web-app 端口探测；`docs/dsh-isolated-kernel-plan.md` 的 K0 已完成。
- W1：AI 分栏嵌 WebView2；去掉 egui 自己画的 `draw_ai_native` 文字层（保留待机空态）。
- W2：隔离验证（主 DSH 关掉 AI 分栏仍可用、session 不串）。
- 备选：如果 WebView2 在这台机器不可用 → 用系统浏览器窗口打开同 URL（同 DSH 原版 UI）。


## 硬要求（小蛋糕 19:14）

**一模一样，只是尺寸不同**：必须直接渲染 DSH 原版 Web UI 的同一套 DOM/CSS/字体/字号/图标/文案（dsh-web-app 产物原样）；只允许容器尺寸变成 workbench body（约 600×346）由 DSH 自身响应式规则收缩。**禁止**再用 egui 手绘模仿、禁止自行改配色/间距/文案。
