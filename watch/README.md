# 岛仔手表端（Redmi Watch 6）

M0 探路工程。目的**只有一个**：在真机上回答「快应用的 `fetch` 能不能打到 PC 的局域网地址」，
以及延迟多少。没通过之前不写正式 UI。

## 一、准备

| 项 | 说明 |
| --- | --- |
| 手表 | Redmi Watch 6（Vela 4.0，432×514，无 Wi-Fi） |
| 手机 | 小米手机（Redmi K80 Ultra）+ 小米运动健康，**手机与 PC 连同一个 Wi-Fi** |
| 工具 | 小米 AIoT-IDE（VSCode 定制版），官方下载：`iot.mi.com/vela` |
| 依赖 | 新建项目后 `npm i`；npm 慢就在项目根建 `.npmrc` 写 `registry="https://registry.npmmirror.com/"` |

## 二、PC 侧要有一条能收请求的通道

M0 阶段**先用最笨的办法验证网络**：在 PC 上起一个最小的监听，专门回答 `ping`，
不要去改岛仔（岛仔的手表通道还没做）。

```bash
# 在 PC 上跑（PowerShell / bash 都行），把 <PC内网IP> 换成 192.168.5.200（本机以太网地址；换机器用 ipconfig 看）
python - <<'EOF'
import http.server, json
class H(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        n = int(self.headers.get('Content-Length', 0)); self.rfile.read(n)
        self.send_response(200); self.send_header('Content-Type','application/json'); self.end_headers()
        self.wfile.write(json.dumps({"ok": True, "route": self.path}).encode())
    def log_message(self, *a): print(self.path)
http.server.HTTPServer(('0.0.0.0', 47840), H).serve_forever()
EOF
```

然后先在这台 PC 上验证：`curl -X POST http://127.0.0.1:47840/w/ping -d '{}'` 应返回 `{"ok": true, ...}`。

> 注意：Windows 防火墙可能拦 47840。第一次跑时允许「专用网络」；还不行就临时关掉防火墙测一次，
> 确认是防火墙问题再决定加规则。

## 三、把工程导入 AIoT-IDE 并装到手表

1. AIoT-IDE 打开本目录 `watch/`（不是 `watch/src`）
2. 确认设备类型是 **watch**、设计宽度 **432**（`src/manifest.json` 里已写好）
3. 菜单里的「调试 / 真机预览」→ 生成 `.debug.rpk`
4. 装到手表任选一条：
   - 表盘自定义工具 → 工具 → **蓝牙一键安装** → 从「下载」里选刚才的 rpk
   - AstroBox 电脑端拖拽
   - 装之前手表要进「设置 → 我的设备 → 连接新手机」，否则蓝牙通道不让你装
5. 装完**重新连一次小米运动健康**（Vela 的网络权限要重连后才生效——这是官方文档写的坑）

## 四、按这四个按钮，把结果拍给我

| 按钮 | 说明什么 |
| --- | --- |
| `ping` | **能不能通**。通 → 屏幕显示 `200 · xxx ms`；不通 → 显示失败原因（超时 / 拒绝 / 明文被禁） |
| `state` | 这条路由 M0 的假服务器也返回 ok，用来确认请求头与长一点路径都没问题 |
| `音量 +5` | 同理，验证带 body 的 POST |
| `延迟 ×5` | 连打 5 次，给出总耗时，用来算「手表 → 手机 → PC」单程延迟 |

页面上的 PC 地址默认 `http://192.168.5.200:47840`（这台 PC 的以太网地址），换机器就改这一行。
**IP 一定要用手机能 ping 通的那个**（手机浏览器打开 `http://IP:47840/w/ping` 能出东西，就说明对了）。

## 五、四种结果，对应四条路

| 现象 | 结论 |
| --- | --- |
| 显示 `200 · <300ms` | **最好**。方案 A 成立，直接走局域网 HTTP |
| 显示 `200` 但 >800ms | 成立但慢。审批超时放宽到 180 秒，轮询降到 0.5 秒 |
| 失败且提示证书 / HTTPS | Vela 强制 HTTPS → 岛仔要自签证书 + 手表信任，或者用树莓派挂个 HTTPS 反代 |
| 失败且提示网络不可达 / 域名不允许 | 内网被禁 → 方案 A 不成立，改走「手机伴侣 App」或树莓派中转 |

## 六、已知不确定点（别当成 bug）

- `.ux` 的 `input type="button"` 与 `@system.fetch` 的参数名以 AIoT-IDE 的补全为准；
  若 import 报错，按 IDE 提示改（有些版本是 `@system.fetch` 默认导出，有些要 `.fetch`）。
- 手表进「省电模式」时后台请求会被杀，按按钮时确保屏幕亮着。
- 这个 App 只有一个页面，等 M1 的岛仔手表通道做好后会被替换成三页正式版。

## 七、下一步

M0 通过 → 我做 M1：岛仔的 `/w/*` 路由（独立端口 47840、独立令牌、限流、审计、设置页开关）。
那时候这个探路页换成正式的三页（审批 / 媒体 / 音量）。
