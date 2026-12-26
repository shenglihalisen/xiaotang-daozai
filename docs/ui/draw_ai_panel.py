# -*- coding: utf-8 -*-
"""岛仔 AI 对话框 UI 设计稿（Pillow 渲染）：主界面 / Claude 新对话 / 输入框放大 / 标注板。"""
import os
from PIL import Image, ImageDraw, ImageFont

W, H = 432, 514
S = 2
BG = (10, 11, 14, 255)
PANEL = (16, 19, 25, 255)
CARD = (22, 24, 30, 255)
CARD2 = (28, 31, 39, 255)
INSET = (20, 23, 31, 255)
BORDER = (44, 49, 60, 255)
TEXT = (241, 244, 248, 255)
SUB = (153, 161, 173, 255)
FAINT = (102, 112, 125, 255)
ACCENT = (242, 169, 59, 255)
BLUE = (61, 116, 255, 255)
GREEN = (88, 194, 125, 255)
BEZEL = (4, 5, 8)
FONT_DIR = r"C:\Windows\Fonts"
_cache = {}


def font(size, bold=False):
    k = (size, bold)
    if k not in _cache:
        _cache[k] = ImageFont.truetype(os.path.join(FONT_DIR, "msyhbd.ttc" if bold else "msyh.ttc"), size * S)
    return _cache[k]


def tw(d, s, f):
    return d.textlength(s, font=f) / S


def wrap(d, s, f, maxw):
    out = []
    for para in s.split("\n"):
        cur = ""
        for ch in para:
            if tw(d, cur + ch, f) <= maxw:
                cur += ch
            else:
                out.append(cur)
                cur = ch
        out.append(cur)
    return "\n".join(out)


class Canvas:
    def __init__(self, w=W, h=H):
        self.w, self.h = w, h
        self.img = Image.new("RGBA", (w * S, h * S), BG)
        self.d = ImageDraw.Draw(self.img)

    def rr(self, box, radius, fill=None, outline=None, width=1):
        self.d.rounded_rectangle([v * S for v in box], radius=radius * S, fill=fill, outline=outline, width=width * S)

    def circle(self, cx, cy, r, fill=None, outline=None):
        self.d.ellipse(((cx - r) * S, (cy - r) * S, (cx + r) * S, (cy + r) * S), fill=fill, outline=outline)

    def text(self, x, y, s, size, color=TEXT, bold=False, anchor="la", maxw=None, lines=None):
        f = font(size, bold)
        if maxw is not None:
            s = wrap(self.d, s, f, maxw)
            if lines is not None:
                s = "\n".join(s.split("\n")[:lines])
        self.d.multiline_text((x * S, y * S), s, font=f, fill=color, anchor=anchor, spacing=3 * S)

    def line(self, box, fill):
        self.d.rectangle([v * S for v in box], fill=fill)

    def save(self, path, radius=22):
        im = self.img.resize((self.w, self.h), Image.LANCZOS).convert("RGB")
        if radius:
            mask = Image.new("L", (self.w, self.h), 0)
            ImageDraw.Draw(mask).rounded_rectangle((0, 0, self.w - 1, self.h - 1), radius=radius, fill=255)
            out = Image.new("RGB", (self.w, self.h), BEZEL)
            out.paste(im, (0, 0), mask)
            im = out
        im.save(path)


AGENTS = [
    ("Claude", (217, 119, 87)),
    ("Codex", (122, 111, 240)),
    ("Pi", (52, 178, 123)),
    ("DSH", (78, 161, 255)),
    ("OpenCode", (179, 179, 179)),
    ("小 agent", (242, 169, 59)),
]


def sidebar(c, selected):
    c.rr((12, 54, 108, 502), 16, PANEL)
    c.text(24, 64, "AGENT", 10, FAINT, bold=True)
    y = 86
    for name, dot in AGENTS:
        if name == selected:
            c.rr((18, y, 102, y + 44), 10, (38, 42, 54, 255))
            c.line((18, y + 10, 21, y + 34), ACCENT)
        c.circle(31, y + 22, 4, dot)
        c.text(41, y + 22, name, 14 if len(name) < 8 else 13, TEXT if name == selected else SUB,
               bold=name == selected, anchor="lm")
        y += 50
    c.rr((20, 458, 100, 492), 9, CARD2)
    c.text(60, 475, "＋ 新对话", 12, ACCENT, anchor="mm")


def workspace_row(c, text="工作区  D:\\workbuddyprojets\\…\\daozai  ▼"):
    c.rr((116, 86, 420, 114), 10, (23, 27, 36, 255))
    c.text(126, 100, text, 12, SUB, anchor="lm")


def chrome(c):
    c.text(18, 16, "岛仔 AI", 20, TEXT, bold=True)
    c.rr((310, 14, 414, 40), 13, CARD2)
    c.text(362, 27, "＋ 新对话", 12, ACCENT, anchor="mm")
    c.line((0, 48, 432, 49), BORDER)


def tool_chip(c, x, y, label, ok=True):
    w = tw(c.d, label, font(11)) + 22
    c.rr((x, y, x + w, y + 22), 8, (24, 43, 34, 255) if ok else CARD2)
    c.text(x + 8, y + 11, label, 11, GREEN if ok else SUB, anchor="lm")


def composer(c, y0, text="", placeholder="给小 agent 发消息…", attaches=False, model="DeepSeek V4.1 Flash", compact=False):
    """底部输入块：多行文本 + 附件 chip + 一行工具条（+ 技能 权限）/（模型 语音 发送）"""
    c.rr((116, y0, 420, 502), 18, INSET, BORDER, 1)
    # 输入文本 / 占位
    if text:
        c.text(130, y0 + 14, text, 16, TEXT, maxw=278, lines=3)
    else:
        c.text(130, y0 + 18, placeholder, 16, FAINT)
    # 光标
    if text:
        f = font(16)
        last = text.split("\n")[-1]
        c.line((130 + tw(c.d, last, f) + 2, y0 + 16, 130 + tw(c.d, last, f) + 4, y0 + 36), ACCENT)
    if attaches:
        c.rr((126, y0 + 46, 250, y0 + 76), 9, (37, 43, 56, 255))
        c.text(134, y0 + 61, "图  screenshot.png  ×", 11, TEXT, anchor="lm")
        c.rr((256, y0 + 46, 366, y0 + 76), 9, (37, 43, 56, 255))
        c.text(264, y0 + 61, "文  方案.md  ×", 11, TEXT, anchor="lm")
    ty = y0 + (84 if attaches else 66)
    # 工具第一行：＋ 技能 权限
    c.circle(134, ty + 14, 14, CARD2)
    c.text(134, ty + 14, "＋", 20, TEXT, anchor="mm")
    c.rr((156, ty, 212, ty + 28), 8, CARD2)
    c.text(184, ty + 14, "技能 ▼", 12, SUB, anchor="mm")
    c.rr((218, ty, 330, ty + 28), 8, (34, 37, 47, 255))
    c.text(274, ty + 14, "完全权限 ▼", 12, ACCENT, anchor="mm")
    # 第二行：模型 …… 语音 发送
    ty2 = ty + 34
    c.rr((126, ty2, 300, ty2 + 30), 9, CARD2)
    c.text(135, ty2 + 15, ("模型 · " + model + "  ▼") if not compact else ("模型 · " + model + " ▼"), 12, SUB, anchor="lm")
    c.circle(352, ty2 + 15, 14, CARD2)
    c.text(352, ty2 + 15, "麦", 12, SUB, anchor="mm")
    c.circle(392, ty2 + 15, 15, BLUE)
    # send arrow (drawn)
    c.line((386, ty2 + 10, 398, ty2 + 15), BLUE)
    c.d.polygon([(398 * S, (ty2 + 15) * S), (389 * S, (ty2 + 20) * S), (390 * S, (ty2 + 15) * S), (389 * S, (ty2 + 10) * S)], fill=(255, 255, 255, 255))
    return ty2 + 30


def bubble_user(c, x1, y, text, size=15):
    f = font(size)
    w = min(250, tw(c.d, text, f) + 24)
    h = 30 if tw(c.d, text, f) + 24 <= 250 else 52
    c.rr((x1 - w, y, x1, y + h), 13, (37, 63, 109, 255))
    c.text(x1 - 12, y + 8, text, size, TEXT, anchor="ra")
    return y + h


def bubble_ai(c, y, text, sub=None):
    f = font(15)
    lines = wrap(c.d, text, f, 260).split("\n")
    h = 12 + len(lines) * 20
    c.rr((116, y, 396, y + h), 13, CARD)
    c.text(128, y + 6, "\n".join(lines), 15, TEXT)
    if sub:
        c.text(128, y + h - 16, sub, 10, FAINT)
    return y + h


def screen_main():
    c = Canvas()
    chrome(c)
    sidebar(c, "小 agent")
    c.text(118, 60, "小 agent", 19, TEXT, bold=True)
    c.text(210, 67, "小助手 · 只做小活", 10, FAINT)
    c.text(414, 64, "● 就绪", 11, GREEN, anchor="ra")
    workspace_row(c)
    # 对话
    bubble_user(c, 416, 126, "明天下午3点提醒我开会")
    yy = bubble_ai(c, 168, "已添加待办：开会\n2026-12-27 15:00 提醒")
    tool_chip(c, 120, yy + 4, "√ add_todo")
    bubble_user(c, 416, 252, "再找一下 watch 的方案文档")
    yy2 = bubble_ai(c, 292, "找到 2 个：\nwatch-voice-plan.md、watch6-recorder-research.md")
    tool_chip(c, 120, yy2 + 4, "√ find_files")
    composer(c, 372, text="", placeholder="给小 agent 发消息…", attaches=False, model="DeepSeek V4.1 Flash")
    c.save(os.path.join(OUT, "ai-panel-main.png"))


def screen_claude():
    c = Canvas()
    chrome(c)
    sidebar(c, "Claude")
    c.text(118, 60, "Claude", 19, TEXT, bold=True)
    c.text(200, 67, "本地 Agent · 新对话", 10, FAINT)
    c.text(414, 64, "● 未开始", 11, FAINT, anchor="ra")
    # 新建对话卡
    c.rr((116, 126, 420, 236), 16, CARD)
    c.text(132, 140, "开始新的 Claude 对话", 18, TEXT, bold=True)
    c.text(132, 168, "先选一个工作区（这个目录就是它的 cwd）：", 12, SUB)
    c.rr((132, 190, 404, 222), 9, CARD2)
    c.text(142, 206, "目录  …\\daozai        [选择文件夹]", 12, TEXT, anchor="lm")
    c.text(132, 240, "＋ 引用工作区文件  ·  技能 ▼  ·  权限 ▼ 完全权限", 11, SUB)
    # 空状态说明
    c.text(270, 300, "在下面输入第一句，就开始 Claude 会话", 12, FAINT, anchor="mm")
    composer(c, 372, text="", placeholder="给 Claude 发消息…", model="跟随 CLI", compact=True)
    c.save(os.path.join(OUT, "ai-panel-claude.png"))


def screen_composer():
    """单独放大输入框（对照用户截图的 945x173 样式）。"""
    w, h = 945, 173
    c = Canvas(w, h)
    c.rr((0, 0, w, h), 0, (255, 255, 255, 255))
    c.rr((8, 8, w - 8, h - 8), 26, (255, 255, 255, 255), (220, 223, 230, 255), 1)
    c.text(30, 25, "给小 agent 发消息，或者 Ctrl+Enter 换行…", 24, (120, 126, 138, 255))
    # bottom row
    c.circle(54, 125, 23, (241, 243, 246, 255))
    c.text(54, 125, "＋", 30, (55, 62, 74, 255), anchor="mm")
    c.text(88, 125, "完全权限 ▼", 22, (95, 103, 117, 255), anchor="lm")
    c.text(268, 125, "技能 ▼", 22, (95, 103, 117, 255), anchor="lm")
    c.text(380, 125, "DeepSeek V4.1 Flash · Max ▼", 22, (115, 122, 135, 255), anchor="lm")
    c.text(818, 125, "语音", 18, (95, 103, 117, 255), anchor="mm")
    c.circle(885, 125, 25, (59, 102, 245, 255))
    c.text(885, 125, "↑", 30, (255, 255, 255, 255), bold=True, anchor="mm")
    c.save(os.path.join(OUT, "ai-panel-composer-closeup.png"), radius=0)


def screen_board():
    """1200x760 标注板：左边主图（放大），右边编号说明。"""
    bw, bh = 1200, 760
    img = Image.new("RGB", (bw, bh), (16, 18, 24))
    d = ImageDraw.Draw(img)
    main = Image.open(os.path.join(OUT, "ai-panel-main.png")).resize((432 * S // 2 * 2, 514 * S // 2 * 2))
    mw, mh = 540, 642
    main = main.resize((mw, mh))
    img.paste(main, (24, 58))

    tf = ImageFont.truetype(os.path.join(FONT_DIR, "msyhbd.ttc"), 30)
    d.text((24, 16), "岛仔 AI 对话框 · UI 设计稿（432×514 岛内）", font=tf, fill=(241, 244, 248))

    lines = [
        ("①", "左侧 Agent 栏：Claude / Codex / Pi / DSH / OpenCode / 小 agent（高亮=选中）＋ 新对话 —— 所有 agent 共用同一个对话框，只是背后的会话不同"),
        ("②", "当前 agent 名 + 状态点（就绪 / 未开始 / 运行中）"),
        ("③", "工作区 chip：点开选文件夹（本地 agent 的 cwd，也当 find_files 的根）"),
        ("④", "对话区：用户/助手气泡 + 工具卡（√ add_todo / √ find_files）"),
        ("⑤", "输入框：多行，回车发送"),
        ("⑥", "＋ 附件：图片 / 文件 / 文件夹 / 截图（图标 + 可删 chip）"),
        ("⑦", "技能 ▼：可选已装 skill（可多选）"),
        ("⑧", "权限 ▼：完全权限 / 只读 / 逐次确认（规范权限）"),
        ("⑨", "模型 ▼：DeepSeek V4.1 Flash / 跟随 CLI …"),
        ("⑩", "发送 ↑（蓝圆）/ 语音（麦）"),
    ]
    f2 = ImageFont.truetype(os.path.join(FONT_DIR, "msyh.ttc"), 18)
    fn = ImageFont.truetype(os.path.join(FONT_DIR, "msyhbd.ttc"), 22)

    def wrap_px(text, fnt, maxw):
        out, cur = [], ""
        for ch in text:
            if d.textlength(cur + ch, font=fnt) <= maxw:
                cur += ch
            else:
                out.append(cur)
                cur = ch
        out.append(cur)
        return "\n".join(out)

    y = 86
    for n, txt in lines:
        d.text((590, y), n, font=fn, fill=(242, 169, 59))
        wrapped = wrap_px(txt, f2, 550)
        d.multiline_text((636, y), wrapped, font=f2, fill=(225, 230, 238), spacing=5)
        y += max(44, len(wrapped.split("\n")) * 26 + 18)

    d.text((590, 700), "交互：选 agent → 选工作区 → 输入/附件/技能 → 选权限与模型 → 发送 ↑",
           font=ImageFont.truetype(os.path.join(FONT_DIR, "msyh.ttc"), 18), fill=(150, 158, 172))
    img.save(os.path.join(OUT, "ai-panel-board.png"))


if __name__ == "__main__":
    OUT = os.path.dirname(os.path.abspath(__file__))
    os.makedirs(OUT, exist_ok=True)
    screen_main()
    screen_claude()
    screen_composer()
    screen_board()
    print("saved to", OUT)
