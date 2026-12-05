# 岛仔手表端（Redmi Watch 6）

M0 探路工程。目的**只有一个**：在真机上回答「Vela 快应用的 `fetch` 能不能打到 PC 的局域网地址」，
以及延迟多少。没通过之前不写正式 UI。

> 本文按官方文档（`iot.mi.com/vela/quickapp/zh/`）校对过。几处与常见「快应用」教程不一样，
> 已经踩掉了：页面状态用 `private`（不是 `data`）、事件用 `@click`、尺寸用 **px 按 designWidth 缩放**
> （不是 dp）、`input` **没有文本输入框**、样式**不支持后代选择器**。

## 一、准备

| 项 | 说明 |
| --- | --- |
| 手表 | Redmi Watch 6（Vela 4.0，432×514，无 Wi-Fi）。官方接口支持表里 **fetch 明确支持 RW6** |
| 手机 | Redmi K80 Ultra + 小米运动健康，**手机与 PC 连同一个 Wi-Fi** |
| 工具 | AIoT-IDE（已装）。打开**本目录 `watch/`**（它认 `src/manifest.json` 里的 `deviceTypeList`） |
| 依赖 | 打开项目后按右侧开发向导 `npm i`；失败就在项目根建 `.npmrc` 写 `registry="https://registry.npmmirror.com/"` |

## 二、先改一个地方

`src/common/config.js`：

```js
export default {
  host: 'http://192.168.5.200:47840',   // PC 的局域网地址 + 手表通道端口
  token: ''                             // M0 的假服务器不校验，留空
}
```

手表上 `input` 不支持文本输入，所以 M0 把地址写死在这里，改完重新打包。
（正式版会用「岛仔显示 6 位配对码 + 手表数字键盘」的方式，不用手打地址。）

## 三、PC 侧起一个假服务器

M0 不碰岛仔，先用最小服务验证网络。PowerShell 或 bash 都行：

```bash
python - <<'EOF'
import http.server, json
class H(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        n = int(self.headers.get('Content-Length', 0)); self.rfile.read(n)
        body = json.dumps({"ok": True, "route": self.path}).encode()
        self.send_response(200)
        self.send_header('Content-Type','application/json')
        self.send_header('Content-Length', str(len(body)))
        self.end_headers(); self.wfile.write(body)
    def log_message(self, fmt, *args): print(self.path, flush=True)
http.server.HTTPServer(('0.0.0.0', 47840), H).serve_forever()
EOF
```

先在本机验证：`curl -X POST http://127.0.0.1:47840/w/ping -d '{}'` 要回 `{"ok": true, ...}`。

> Windows 防火墙第一次会拦 47840，允许「专用网络」。手机浏览器先打开
> `http://192.168.5.200:47840/w/ping`（POST 用不了就随便 GET 一下，看到 501 也算通）确认手机能到 PC。

## 四、在 AIoT-IDE 里跑起来

1. `文件 > 打开文件夹` → 选 `watch/`
2. 右侧开发向导装依赖（`npm i`）
3. 连真机：手表先进「设置 → 我的设备 → 连接新手机」，用手机/IDE 的蓝牙通道
4. banner 栏点 **调试**（或 **打包** 出 `dist/` 里的 `.debug.rpk`）
5. 装完**重新连一次小米运动健康**——Vela 的网络权限要重连后才生效

## 五、按四个按钮，把屏幕拍给我

| 按钮 | 预期 | 说明什么 |
| --- | --- | --- |
| `ping` | `ping · 12ms · HTTP 200 {"ok":true,...}` | **能不能通**。失败会写 `code=` 与错误文本 |
| `state` | 同上，路径 `/w/state` | 换路径也通，说明拼接没问题 |
| `音量 +5` | 带 JSON body 的 POST 也通 | 说明 `data` 与 `Content-Type` 组合正确 |
| `延迟 ×5` | `5 次完成 · 成功 5 · 总 xxx ms · 单次约 xx ms` | 手表→手机→PC 的真实往返延迟 |

失败的错误码含义（官方通用错误码）：`201` 用户拒绝、`202` 参数错、`203` 不支持、`204` 超时、
`205` 重复提交、`207` 拒绝且不再询问、`300` I/O 错误。

## 六、四种结果对应四条路

| 现象 | 结论 |
| --- | --- |
| `HTTP 200` 且 <300ms | **方案 A 成立**，局域网明文 HTTP 直连，按计划走 M1 |
| `HTTP 200` 但 >800ms | 成立但慢：轮询降到 0.5 秒，审批窗口放宽到 180 秒 |
| `code=203/300` 或提示协议不允许 | 可能只允许 HTTPS：岛仔自签证书 + 手表信任，或走树莓派 HTTPS 反代 |
| `code=204` 或网络不可达，PC 上没看到请求日志 | 内网被禁 → 方案 A 不成立，改走手机伴侣 App 或树莓派中转 |

## 七、已知不确定点

- `scroll` 组件这次没用（怕属性名记错），结果区用 `text lines="7"` 截断显示。
- `swiper`（三页左右滑）官方文档确认存在，M2 再用。
- 手表进省电模式时后台请求会被杀，按按钮时确保亮屏。

## 八、下一步

M0 通了 → M1：岛仔加 `/w/*` 路由（独立端口 47840、配对码鉴权、限流、审计、设置页开关），
这个探路页换成正式的三页（审批 / 媒体 / 音量）。
