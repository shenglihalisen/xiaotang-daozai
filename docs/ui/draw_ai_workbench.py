# -*- coding: utf-8 -*-
"""岛仔 AI 对话框 v2 —— 并进「工作台」页：无左栏 agent，agent 选择横排在对话框上面。
（740×456 工作台 full 尺寸；左侧保留工作台自己的分栏导航，多一个「AI」分栏。）"""
import os, sys
from PIL import Image, ImageDraw, ImageFont

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import draw_ai_panel as D

W, H = 740, 456
AGENTS = ["小 agent", "Claude", "Codex", "Pi", "DSH", "OpenCode"]
DOT = {"小 agent": D.ACCENT, "Claude": (217, 119, 87), "Codex": (122, 111, 240), "Pi": (52, 178, 123),
       "DSH": (78, 161, 255), "OpenCode": (179, 179, 179)}


def chip(c, x, y, text, selected=False, size=14):
    f = D.font(size, selected)
    w = int(D.tw(c.d, text, f) + (30 if selected else 22))
    c.rr((x, y, x + w, y + 30), 15, (44, 39, 24) if selected else D.CARD2,
         D.ACCENT if selected else D.BORDER, 1)
    c.circle(x + 13, y + 15, 3.5, DOT.get(text, D.SUB))
    c.text(x + 21, y + 15, text, size, D.TEXT if selected else D.SUB, bold=selected, anchor="lm")
    return x + w + 6


def workbench_rail(c, selected_ai=True, active_tab="AI 助手"):
    c.rr((14, 38, 114, 446), 12, D.PANEL)
    tabs = ["今天", "待办", "日程", "置物架", "剪贴板", "AI 助手"]
    y = 44
    for i, name in enumerate(tabs):
        on = name == active_tab
        if on:
            c.rr((20, y, 108, y + 32), 9, (45, 38, 22, 255))
            c.line((20, y + 8, 23, y + 24), D.ACCENT)
        c.circle(33, y + 16, 4, D.ACCENT if on else D.FAINT)
        c.text(44, y + 16, name, 13, D.TEXT if on else D.SUB, bold=on, anchor="lm")
        y += 36
    c.text(26, 396, "保护", 11, D.FAINT)
    c.text(26, 420, "收尾", 11, D.FAINT)


def top_bar(c):
    c.rr((124, 40, 724, 70), 10, D.INSET, D.BORDER, 1)
    c.circle(138, 55, 8, D.CARD2)
    c.text(138, 55, "＋", 16, D.SUB, anchor="mm")
    c.text(154, 55, "记一条待办，或搜索全部内容", 13, D.FAINT, anchor="lm")
    c.text(714, 55, "Ctrl+Shift+Space", 10, D.FAINT, anchor="rm")


def agent_bar(c, selected="小 agent"):
    x = 124
    for a in AGENTS:
        x = chip(c, x, 78, a, a == selected)
    c.text(722, 93, "＋ 新对话", 13, D.ACCENT, anchor="rm")
    c.line((124, 116, 724, 117), D.BORDER)


def wb_bubble_user(c, x1, y, text, size=15):
    f = D.font(size)
    w = int(D.tw(c.d, text, f) + 24)
    c.rr((x1 - w, y, x1, y + 30), 13, (37, 63, 109, 255))
    c.text(x1 - 12, y + 15, text, size, D.TEXT, anchor="rm")
    return y + 30


def wb_bubble_ai(c, y, text):
    f = D.font(15)
    strn = D.wrap(c.d, text, f, 470)
    n = len(strn.split("\n"))
    h = 12 + n * 20
    c.rr((124, y, 124 + int(D.tw(c.d, strn.split("\n")[0], f)) + 30, y + h), 13, D.CARD)
    c.text(136, y + 6, strn, 15, D.TEXT)
    return y + h


def tchip(c, x, y, label):
    w = int(D.tw(c.d, label, D.font(11)) + 22)
    c.rr((x, y, x + w, y + 22), 8, (24, 43, 34, 255))
    c.text(x + 8, y + 11, label, 11, D.GREEN, anchor="lm")


def composer(c, y0=314, placeholder="给小 agent 发消息…", attaches=False, model="DeepSeek V4.1 Flash"):
    c.rr((124, y0, 724, 436), 18, D.INSET, D.BORDER, 1)
    c.text(138, y0 + 12, placeholder, 16, D.FAINT)
    if attaches:
        c.rr((132, y0 + 36, 250, y0 + 64), 9, (37, 43, 56, 255))
        c.text(140, y0 + 50, "图  screenshot.png  ×", 11, D.TEXT, anchor="lm")
        c.rr((256, y0 + 36, 360, y0 + 64), 9, (37, 43, 56, 255))
        c.text(264, y0 + 50, "文  方案.md  ×", 11, D.TEXT, anchor="lm")
    by = y0 + (70 if attaches else 48)
    c.circle(142, by + 14, 14, D.CARD2)
    c.text(142, by + 14, "＋", 20, D.TEXT, anchor="mm")
    c.rr((162, by, 216, by + 28), 8, D.CARD2)
    c.text(189, by + 14, "技能 ▼", 12, D.SUB, anchor="mm")
    c.rr((222, by, 338, by + 28), 8, (34, 37, 47, 255))
    c.text(280, by + 14, "权限 完全权限 ▼", 12, D.ACCENT, anchor="mm")
    c.rr((424, by, 610, by + 28), 9, D.CARD2)
    c.text(434, by + 14, "模型 " + model + " ▼", 12, D.SUB, anchor="lm")
    c.text(652, by + 14, "语音", 14, D.SUB, anchor="mm")
    c.circle(700, by + 14, 15, D.BLUE)
    c.text(700, by + 14, "↑", 24, (255, 255, 255, 255), bold=True, anchor="mm")


def screen_workbench(selected="小 agent"):
    c = D.Canvas(W, H)
    workbench_rail(c)
    top_bar(c)
    agent_bar(c, selected)
    if selected == "小 agent":
        y = 124
        y = wb_bubble_user(c, 724, y, "明天下午3点提醒我开会") + 6
        y = wb_bubble_ai(c, y, "已添加待办：开会\n2026-12-27 15:00 提醒") + 4
        tchip(c, 128, y, "√ add_todo"); y += 28
        y = wb_bubble_user(c, 724, y + 6, "再找一下 watch 的方案文档") + 6
        y = wb_bubble_ai(c, y, "找到 2 个：watch-voice-plan.md、watch6-recorder-research.md") + 4
        tchip(c, 128, y, "√ find_files")
        composer(c, 350, "给小 agent 发消息…")
        c.save(os.path.join(D.OUT, "ai-panel-main.png"))
    else:
        # Claude 选中：同一对话框的「新对话」空态
        c.rr((124, 124, 724, 260), 16, D.CARD)
        c.text(142, 138, "开始新的 Claude 对话", 20, D.TEXT, bold=True)
        c.text(142, 170, "选一个工作区（这个目录就是它的 cwd）：", 13, D.SUB)
        c.rr((142, 192, 706, 224), 9, D.CARD2)
        c.text(152, 208, "目录  …\\daozai        [选择文件夹]", 13, D.TEXT, anchor="lm")
        c.text(142, 234, "＋ 引用工作区文件   ·   技能 ▼   ·   权限 完全权限 ▼", 12, D.SUB)
        c.text(424, 300, "在下面输入第一句，就开始 Claude 会话", 13, D.FAINT, anchor="mm")
        composer(c, 350, "给 Claude 发消息…", model="跟随 CLI")
        c.save(os.path.join(D.OUT, "ai-panel-claude.png"))


def screen_board2():
    bw, bh = 1200, 760
    img = Image.new("RGB", (bw, bh), (16, 18, 24))
    d = ImageDraw.Draw(img)
    m = Image.open(os.path.join(D.OUT, "ai-panel-main.png")).resize((740, 456))
    img.paste(m, (20, 70))
    tf = ImageFont.truetype(os.path.join(D.FONT_DIR, "msyhbd.ttc"), 28)
    d.text((20, 18), "岛仔 AI 对话框 v2 · 并进「工作台」（740×456）", font=tf, fill=(241, 244, 248))
    f2 = ImageFont.truetype(os.path.join(D.FONT_DIR, "msyh.ttc"), 17)
    lines = [
        "① 工作台左侧分栏多一个「AI 助手」：与 今天/待办/日程/置物架/剪贴板 并列（这是工作台的导航，不是 agent 栏）",
        "② Agent 选择横排放在对话框上面：小 agent / Claude / Codex / Pi / DSH / OpenCode（高亮=选中）＋ 新对话",
        "③ 工作台原有顶部输入条保留（记待办/搜索）",
        "④ 对话区：气泡 + 工具卡；⑤ 输入框：多行，回车发送",
        "⑥ ＋：图片 / 文件 / 文件夹 / 截图；⑦ 技能▼；⑧ 权限 完全权限▼；⑨ 模型▼；⑩ 发送↑",
        "所有 agent 共用同一套对话区与输入框 —— 只是选中的 agent 不同",
    ]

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
    for t in lines:
        w = wrap_px("· " + t, f2, 405)
        d.multiline_text((780, y), w, font=f2, fill=(225, 230, 238), spacing=4)
        y += max(30, len(w.split("\n")) * 24 + 12)
    foot = "布局：左 100px 工作台导航｜上 30px 原输入条｜agent 横条 38px｜对话区｜底部 122px 输入框"
    d.multiline_text((780, y + 12), wrap_px(foot, f2, 405), font=f2, fill=(150, 158, 172), spacing=4)
    img.save(os.path.join(D.OUT, "ai-panel-board.png"))


if __name__ == "__main__":
    D.OUT = os.path.dirname(os.path.abspath(__file__))
    screen_workbench("小 agent")
    screen_workbench("Claude")
    screen_board2()
    print("workbench mock saved")
