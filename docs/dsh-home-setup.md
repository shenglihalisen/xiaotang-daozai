# 独立 DSH_HOME 重建指南 / Rebuilding the isolated DSH_HOME

> 适用：换机、重装系统、清理 `%APPDATA%\Daozai` 后恢复岛仔 AI 分栏的独立内核。
> Applies after moving to a new machine, reinstalling Windows, or clearing `%APPDATA%\Daozai`.
> 权威背景见 `HANDOFF.md` §3.3 / §3.4 / §11.4；本文件不含任何密钥。
> See `HANDOFF.md` §3.3 / §3.4 / §11.4 for background. This file contains no secrets.

## 1. 组成 / What lives where

| 路径 | 作用 | 是否可重建 |
|---|---|---|
| `%APPDATA%\Daozai\dsh-home\profiles\daozai-sdk\` | 岛仔 AI 内核的实际 profile | 可重建（本指南） |
| `profiles\daozai-sdk\cordis.patch.yml` | 默认 preset = `daozai-slim` + Magpie provider 模型表 | 从主 DSH 导入或按第 3 节最小模板写 |
| `profiles\daozai-sdk\package.json` | bundles 清单 | `plugin add` 自动生成 |
| `%APPDATA%\Daozai\dsh-home\.credentials.yaml` | `MAGPIE_GATEWAY_KEY` 等凭据 | **不可重建，须从主 DSH 安全迁移** |
| `C:\Users\<你>\.dsh\settings.yaml` | 主 DSH 的 provider 配置（参考源） | 主 DSH 自带 |
| `C:\Users\<你>\.dsh\.credentials.yaml` | 主 DSH 凭据（参考源） | 主 DSH 自带 |
| `integrations\daozai-slim-preset\` | 岛仔精简 agent preset（仓库内） | 随代码仓库 |

Release 只带 `daozai.exe` 与手表 `.rpk`，**不包含** `dsh-home`。换机后若跳过本指南，`dsh_sdk` 会因缺 profile 或凭据启动失败，界面显示红字状态提示。

## 2. 重建步骤 / Steps

前置：安装 DSH，并确认 `DSH_INSTALL_DIR` 指向 `<DSH>\resources\app\dsh`（缺省兜底为 `D:\app\dsh\resources\app\dsh`）；主 DSH 已配置 Magpie provider 且 `http://127.0.0.1:3425/v1` 可用。

在 PowerShell 中执行（`$r` 改为你的仓库路径）：

```powershell
$r = 'D:\workbuddyprojets\2026-11-28-22-04-31\daozai'
$home = "$env:APPDATA\Daozai\dsh-home"
$dsh = if ($env:DSH_INSTALL_DIR) { $env:DSH_INSTALL_DIR } else { 'D:\app\dsh\resources\app\dsh' }

# 1) 创建 daozai-sdk profile：必须用 sdk-preset，不能用 sdk-minimal 或 sdk
#    （后两者缺 agentPresets 服务，daozai-slim 会一直 waiting for service）
node "$dsh\lib\bin.js" --profile daozai-sdk --from-default-profile sdk-preset --dump-config

# 2) 装入岛仔精简 preset（仓库内目录，按新机器实际路径）
node "$dsh\lib\bin.js" --profile daozai-sdk plugin --profile daozai-sdk add "$r\integrations\daozai-slim-preset"

# 3) 从主 DSH 导入 provider 配置（会生成 settings.yaml.imported）
#    若 --dump-config 已自动导入 providers，可跳过；检查 cordis.patch.yml 是否含 llm-pi-ai.providers.magpie

# 4) 安全迁移凭据：只复制文件，不打印内容、不进 git
Copy-Item "$env:USERPROFILE\.dsh\.credentials.yaml" "$home\.credentials.yaml" -Force
```

## 3. 关键坑 / Gotchas

1. **模板必须是 `sdk-preset`**：`sdk-minimal` / `sdk` 缺 `agentPresets` 服务。
2. **`package.json` 的 link 是绝对路径**：`plugin add` 写入 `"@daozai/dsh-slim-preset": "link:<r>\integrations\daozai-slim-preset"`。仓库换了盘符或目录后必须重新 `plugin add`，否则 module 找不到。
3. **`cordis.patch.yml` 至少要有两项**（可用第 4 节最小模板）：
   - `agent-preset-registry.config.default = daozai-slim`
   - `llm-pi-ai.config.providers.magpie`（`apiKeyEnv: MAGPIE_GATEWAY_KEY`，`api: openai-completions`，`baseURL: http://127.0.0.1:3425/v1`）
4. **凭据不随 Release 分发**：`.credentials.yaml` / `.bak` 含敏感内容；迁移时只复制，禁止打印、提交或写进日志。
5. **不要复用旧 session id `daozai-ai`**：该名称下有历史污染 transcript，会导致 smoke 无 text。当前 `dsh_sdk` 用 `daozai-<epoch>`。
6. **stdout 可能含非法 UTF-8**：消费者用 raw bytes + `from_utf8_lossy`，不要用 `.lines()`。

## 4. 最小 cordis.patch.yml / Minimal patch

仅在主 DSH 导入不可用时手写；模型表可按实际 Magpie 网关增删。`auto/deepseek-v4.1-flash` 是 `dsh_sdk::start()` 当前使用的模型。

```yaml
- id: agent-preset-registry
  config:
    default: daozai-slim
- id: llm-pi-ai
  name: "@deepseek-ai/dsh-llm-pi-ai"
  config:
    providers:
      magpie:
        displayName: Magpie
        apiKeyEnv: MAGPIE_GATEWAY_KEY
        api: openai-completions
        baseURL: http://127.0.0.1:3425/v1
        models:
          - id: auto/deepseek-v4.1-flash
            name: DeepSeek V4.1 Flash · routing group
            contextWindow: 1000000
            input:
              - text
              - image
            reasoningEfforts:
              off: none
              low: low
              high: high
              max: max
```

## 5. 验收 / Verification

```powershell
cargo +stable-x86_64-pc-windows-gnu test --target x86_64-pc-windows-gnu --features record --lib -- `
  --test-threads=1 --ignored dsh_sdk::tests::sdk_smoke --nocapture
```

约 7–10 秒，得到 `text(N字)` 即通；启动失败时 AI 分栏会以红字显示 `dsh_sdk::status_line()` 的原因。
