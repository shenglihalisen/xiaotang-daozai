# -*- coding: utf-8 -*-
"""设计稿渲染器：按 432x514 画出新 UI（带 72px 圆角屏遮罩），和 index.ux 的 CSS 保持一致。"""
import os
from PIL import Image, ImageDraw, ImageFont

W, H = 432, 514
S = 2
ROUND = 72  # 圆角屏（预览用，CSS 的安全边距按 >=72 的圆角留）

BG = (10, 11, 14, 255)
CARD = (22, 24, 30, 255)
CARD2 = (28, 31, 39, 255)
INSET = (15, 17, 22, 255)
ROW = (22, 24, 30, 255)
TEXT = (241, 244, 248, 255)
SUB = (153, 161, 173, 255)
FAINT = (102, 112, 125, 255)
ACCENT = (242, 169, 59, 255)
GREEN = (63, 159, 102, 255)
GOOD = (88, 194, 125, 255)
BEZEL = (4, 5, 8)

FONT_DIR = r"C:\Windows\Fonts"
_fonts = {}


def font(size, bold=False):
    key = (size, bold)
    if key not in _fonts:
        path = os.path.join(FONT_DIR, "msyhbd.ttc" if bold else "msyh.ttc")
        _fonts[key] = ImageFont.truetype(path, size * S)
    return _fonts[key]


class Canvas:
    def __init__(self):
        self.img = Image.new("RGBA", (W * S, H * S), BG)
        self.d = ImageDraw.Draw(self.img)

    def rr(self, box, radius, fill):
        x0, y0, x1, y1 = [v * S for v in box]
        self.d.rounded_rectangle((x0, y0, x1, y1), radius=radius * S, fill=fill)

    def circle(self, cx, cy, r, fill):
        self.d.ellipse(((cx - r) * S, (cy - r) * S, (cx + r) * S, (cy + r) * S), fill=fill)

    def line(self, box, fill):
        self.d.rectangle([v * S for v in box], fill=fill)

    def text(self, x, y, s, size, color=TEXT, bold=False, anchor="la", max_w=None, lines=None, spacing=4):
        f = font(size, bold)
        if max_w is not None:
            out = []
            for para in s.split("\n"):
                cur = ""
                for ch in para:
                    if self.d.textlength(cur + ch, font=f) <= max_w * S:
                        cur += ch
                    else:
                        out.append(cur)
                        cur = ch
                out.append(cur)
            if lines is not None:
                out = out[:lines]
            s = "\n".join(out)
        self.d.multiline_text((x * S, y * S), s, font=f, fill=color, anchor=anchor, spacing=spacing * S)

    def progress(self, x, y, w, h, pct, color=ACCENT, track=CARD2):
        self.rr((x, y, x + w, y + h), h / 2, track)
        fw = max(h, w * pct / 100.0)
        self.rr((x, y, x + fw, y + h), h / 2, color)

    def save(self, name, outdir):
        im = self.img.resize((W, H), Image.LANCZOS).convert("RGB")
        mask = Image.new("L", (W, H), 0)
        ImageDraw.Draw(mask).rounded_rectangle((0, 0, W - 1, H - 1), radius=ROUND, fill=255)
        out = Image.new("RGB", (W, H), BEZEL)
        out.paste(im, (0, 0), mask)
        out.save(os.path.join(outdir, name))


def topbar(c, title, online=True):
    c.circle(36, 28, 6, ACCENT if title != "没有待处理" else (60, 63, 70, 255))
    c.text(52, 28, title, 20, TEXT, anchor="lm")
    c.text(402, 28, "在线", 15, GOOD, anchor="rm") if online else c.text(402, 28, "离线", 15, FAINT, anchor="rm")


def slide_center():
    return 56 + (H - 56) / 2


# ---------------------------------------------------------------- 01 审批
def approval():
    c = Canvas()
    topbar(c, "等待审批")
    top, pad = 76, 20
    c.rr((16, top, 416, top + 356), 28, CARD)
    c.text(16 + pad, top + pad, "审批", 16, ACCENT, bold=True)
    c.text(416 - pad, top + pad, "看详情 ›", 17, ACCENT, anchor="ra")
    c.text(16 + pad, top + pad + 30, "申请 danger-full-access", 30, TEXT, bold=True, max_w=360, lines=2)
    cx0, cy0 = 16 + 18, top + 104
    c.rr((cx0, cy0, 416 - 18, cy0 + 116), 16, INSET)
    c.text(cx0 + 14, cy0 + 14, "New-Item -ItemType File -Path", 17, (168, 176, 190, 255))
    c.text(cx0 + 14, cy0 + 44, ".\\README.md -Value 'daozai'", 17, (168, 176, 190, 255))
    by = top + 244
    bw = (360 - 12) / 2
    c.rr((16 + pad, by, 16 + pad + bw, by + 92), 22, (36, 40, 48, 255))
    c.text(16 + pad + bw / 2, by + 46, "拒绝", 28, (230, 233, 238, 255), bold=True, anchor="mm")
    c.rr((16 + pad + bw + 12, by, 416 - pad, by + 92), 22, GREEN)
    c.text((16 + pad + bw + 12 + 416 - pad) / 2, by + 46, "允许", 28, (255, 255, 255, 255), bold=True, anchor="mm")
    c.save("01-approval.png", OUT)


# ---------------------------------------------------------------- 02 提问
def question():
    c = Canvas()
    topbar(c, "等你回答")
    top, pad = 74, 18
    c.rr((16, top, 416, 480), 28, CARD)
    c.text(16 + pad, top + pad, "提问", 16, ACCENT, bold=True)
    c.text(416 - pad, top + pad, "看详情 ›", 17, ACCENT, anchor="ra")
    c.text(16 + pad, top + pad + 26, "用哪种方案部署？", 30, TEXT, bold=True, max_w=360, lines=2)
    oy = top + pad + 26 + 52
    for i, (label, picked) in enumerate([("直接覆盖", False), ("先备份再覆盖", True), ("发到测试机", False), ("先别动，明早再说", False)]):
        c.rr((16 + pad, oy, 416 - pad, oy + 50), 16, (44, 51, 64, 255) if picked else (30, 33, 41, 255))
        c.text(16 + pad + 14, oy + 25, str(i + 1), 21, ACCENT if picked else SUB, bold=True, anchor="lm")
        c.text(16 + pad + 44, oy + 25, label, 21, TEXT, anchor="lm")
        oy += 55
    c.rr((16 + pad, oy + 4, 416 - pad, oy + 4 + 60), 20, ACCENT)
    c.text(216, oy + 4 + 30, "提交", 24, (17, 18, 22, 255), bold=True, anchor="mm")
    c.save("02-question.png", OUT)


# ---------------------------------------------------------------- 03 媒体
def media():
    c = Canvas()
    topbar(c, "音乐")
    c.circle(216, 124, 54, CARD2)
    c.circle(216, 124, 40, INSET)
    c.circle(216, 124, 12, ACCENT)
    c.text(216, 192, "起风了", 32, TEXT, bold=True, anchor="ma", max_w=380, lines=2)
    c.text(216, 238, "买辣椒也用券", 22, SUB, anchor="ma")
    c.progress(36, 280, 360, 12, 42)
    c.text(216, 304, "01:48 / 05:12", 17, FAINT, anchor="ma")
    bx, by, gap = 26, 346, 10
    w3 = (380 - gap * 2) / 3
    for i, (label, main) in enumerate([("上一首", False), ("暂停", True), ("下一首", False)]):
        x = bx + i * (w3 + gap)
        c.rr((x, by, x + w3, by + 92), 22, (240, 242, 246, 255) if main else CARD2)
        c.text(x + w3 / 2, by + 46, label, 30 if main else 23,
               (16, 18, 22, 255) if main else (214, 217, 221, 255), bold=main, anchor="mm")
    c.save("03-media.png", OUT)


# ---------------------------------------------------------------- 04 音量
def volume():
    c = Canvas()
    topbar(c, "音量")
    c.text(216, 72, "系统音量", 22, SUB, anchor="ma")
    c.text(216, 104, "47", 128, TEXT, bold=True, anchor="ma")
    c.progress(38, 270, 356, 12, 47)
    ky = 300
    for cx, label in ((112, "−"), (320, "＋")):
        c.rr((cx - 78, ky, cx + 78, ky + 100), 26, CARD2)
        c.text(cx, ky + 50, label, 54, TEXT, bold=True, anchor="mm")
    c.rr((66, 414, 366, 414 + 64), 22, (36, 40, 48, 255))
    c.text(216, 414 + 32, "静音", 24, (214, 217, 221, 255), bold=True, anchor="mm")
    c.save("04-volume.png", OUT)


# ---------------------------------------------------------------- 05 翻页器
def flipper():
    c = Canvas()
    topbar(c, "翻页器")
    c.text(216, 72, "发到：deepseek-harness — 编辑页面", 18, FAINT, anchor="ma", max_w=360, lines=1)
    py = 108
    bw = 170
    for row in range(2):
        for col, label in enumerate([("↑ 上翻", "↓ 下翻"), ("← 上一页", "→ 下一页")][row]):
            x = 41 + col * (bw + 10)
            y = py + row * (104 + 12)
            c.rr((x, y, x + bw, y + 104), 24, CARD2)
            c.text(x + bw / 2, y + 52, label, 27, TEXT, bold=True, anchor="mm")
    y = py + 2 * (104 + 12)
    c.rr((41, y, 391, y + 88), 24, CARD2)
    c.text(216, y + 44, "播放 / 暂停", 23, TEXT, bold=True, anchor="mm")
    c.save("05-flipper.png", OUT)


# ---------------------------------------------------------------- 06 今天
def today():
    c = Canvas()
    topbar(c, "今天")
    y = 62
    todos = [("写技术文档", "18:00"), ("发 v0.6.80", "20:00"), ("看邮件", "")]
    events = [("09:30", "产品评审"), ("14:00", "代码走查"), ("16:30", "周会")]
    c.text(20, y, "待办 3", 20, SUB, bold=True)
    y += 30
    for text, due in todos:
        c.rr((16, y, 416, y + 54), 18, ROW)
        c.text(34, y + 27, "○", 24, ACCENT, anchor="lm")
        c.text(64, y + 27, text, 21, TEXT, anchor="lm")
        if due:
            c.text(400, y + 27, due, 15, FAINT, anchor="rm")
        y += 58
    y += 4
    c.text(20, y, "日程 3", 20, SUB, bold=True)
    y += 30
    for start, title in events:
        c.rr((16, y, 416, y + 54), 18, ROW)
        c.text(34, y + 27, start, 16, ACCENT, anchor="lm")
        c.text(98, y + 27, title, 21, TEXT, anchor="lm")
        y += 58
    c.save("06-today.png", OUT)


# ---------------------------------------------------------------- 07 详情
def detail():
    c = Canvas()
    c.text(28, 38, "‹ 返回", 24, ACCENT, anchor="lm")
    c.text(404, 38, "审批 · DSH", 18, FAINT, anchor="rm")
    c.text(28, 76, "申请 danger-full-access", 30, TEXT, bold=True, max_w=376, lines=2)
    c.text(28, 156, "工具：bash", 18, SUB)
    c.text(28, 184, "目录：D:\\workbuddyprojets\\daozai", 18, SUB, max_w=360, lines=1)
    c.rr((28, 220, 404, 220 + 160), 18, CARD)
    c.text(44, 238, "New-Item -ItemType File", 22, (222, 226, 233, 255))
    c.text(44, 270, "-Path .\\README.md -Value 'daozai'", 22, (222, 226, 233, 255))
    c.text(44, 302, "Write-Output 'ok'", 22, (222, 226, 233, 255))
    c.save("07-detail.png", OUT)


# ---------------------------------------------------------------- 08 配对
def pair():
    c = Canvas()
    c.text(216, 33, "岛仔 · 配对", 28, ACCENT, bold=True, anchor="mm")
    c.text(216, 60, "已连到 DESKTOP-7K2M", 15, SUB, anchor="mm")
    code = "4 8 2 9 1 3".split()
    cw, gap = 56, 5
    total = 6 * cw + 5 * gap
    x = (W - total) / 2
    for d in code:
        c.rr((x, 92, x + cw, 92 + 46), 14, CARD2)
        c.text(x + cw / 2, 115, d, 28, TEXT, bold=True, anchor="mm")
        x += cw + gap
    ks = 80
    rows = [["1", "2", "3"], ["4", "5", "6"], ["7", "8", "9"], ["删", "0", "配对"]]
    y0 = 142
    total_w = 3 * (ks + 8)
    x0 = (W - total_w) / 2
    for r, row in enumerate(rows):
        for col, label in enumerate(row):
            kx = x0 + col * (ks + 8)
            ky = y0 + r * (ks + 4) + 2
            fill, color, size = CARD2, TEXT, 42
            if label == "删":
                fill, color, size = (20, 22, 27, 255), SUB, 24
            if label == "配对":
                fill, color, size = ACCENT, (20, 21, 26, 255), 24
            c.rr((kx, ky, kx + ks, ky + ks), ks / 2, fill)
            c.text(kx + ks / 2, ky + ks / 2, label, size, color, bold=label in ("配对",), anchor="mm")
    c.save("08-pair.png", OUT)


# ---------------------------------------------------------------- 09 空状态
def empty():
    c = Canvas()
    topbar(c, "没有待处理")
    cy = slide_center()
    c.text(216, cy - 20, "一切就绪", 30, (140, 148, 160, 255), bold=True, anchor="mm")
    c.text(216, cy + 22, "AI 要问你的时候会自动出现在这里", 19, FAINT, anchor="mm")
    c.save("09-empty.png", OUT)


# ---------------------------------------------------------------- 10 验证码
def otp():
    c = Canvas()
    topbar(c, "等你回答")
    c.rr((16, 58, 416, 58 + 80), 22, (20, 42, 30, 255))
    c.text(34, 98, "482913", 40, (125, 242, 155, 255), bold=True, anchor="lm")
    c.text(236, 82, "GitHub", 17, (201, 207, 214, 255), anchor="lm")
    c.text(236, 110, "验证码 · 点一下复制", 14, FAINT, anchor="lm")
    c.save("10-otp.png", OUT)


if __name__ == "__main__":
    OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "out")
    os.makedirs(OUT, exist_ok=True)
    for fn in (approval, question, media, volume, flipper, today, detail, pair, empty, otp):
        fn()
    print("saved to", OUT)
