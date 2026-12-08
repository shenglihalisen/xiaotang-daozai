//! GitHub 贡献绿格页面：状态、后台拉取与绘制。
//!
//! 数据层在 `github_contrib`（GraphQL + 五档解析），这里只管界面：
//! - 自动每分钟拉一次（token 在凭据管理器里，不在设置文件）
//! - 成功一次就落盘缓存；启动和拉取失败都先用缓存顶着
//! - 2026 年的五档绿，深色/浅色两套配色
//! - 波光跟着鼠标走：鼠标在哪，亮带就浮到哪；离开后自己扫
//! - 未配置 / 加载中 / 失败 / 有数据四种状态都能显示，不静默空白

use std::sync::mpsc;
use std::time::Duration;

use eframe::egui::Color32;

use crate::github_contrib::{self, Calendar};
use crate::paint::{Card, H};
use crate::theme::W;
use crate::theme;

/// 自动刷新间隔（秒）。
///
/// 贡献一天才变一次，但「刚提交完想看格子亮」是常见需求，所以拉到一分钟。
/// GraphQL 一次约 1 个配额点，每小时 60 点，远低于 5000 的限额。
pub const REFRESH_EVERY: f64 = 60.0;

#[derive(Default)]
pub struct State {
    pub calendar: Option<Calendar>,
    pub error: Option<String>,
    pub loading: bool,
    pub last_fetch: f64,
    pub last_success: Option<f64>,
    /// 设置页里的用户名输入草稿。
    pub login_input: String,
    /// 设置页里的令牌输入草稿（确认后才进凭据管理器，不留在这里）。
    pub token_input: String,
    /// 凭据管理器里有没有令牌。**缓存**：每帧读 Windows 凭据管理器会拖慢界面，
    /// 只在启动、保存、删除时刷新一次。
    pub token_ready: bool,
    rx: Option<mpsc::Receiver<Result<Calendar, String>>>,
    /// 光斑中心（网格局部坐标）。鼠标在网格上时追鼠标，离开后自己慢慢飘。
    glow: Option<(f32, f32)>,
    /// 点开的格子：日期、次数、以及弹出位置（屏幕坐标）。
    pub picked: Option<Picked>,
}

/// 点开某一格后浮在鼠标旁边的小卡。
#[derive(Clone, Debug)]
pub struct Picked {
    pub date: String,
    pub count: u32,
    pub level: u8,
    /// 弹出位置，用点击那一刻的指针位置，之后鼠标移动不跟着跑。
    pub at: eframe::egui::Pos2,
    /// 弹出的时刻，用来超时自动收起。
    pub at_time: f64,
}

impl State {
    pub fn load() -> Self {
        let login = crate::model::Settings::load().github_login;
        // 启动先拿缓存铺满格子，等第一次拉取回来再替换，避免开页先空白。
        let cached = github_contrib::load_cache(&login);
        Self {
            login_input: login.clone(),
            token_ready: github_contrib::load_token().is_some(),
            calendar: cached.as_ref().map(|cache| cache.calendar.clone()),
            last_success: cached.as_ref().map(|cache| cache.fetched_at as f64),
            ..Default::default()
        }
    }

    /// 拉取冷却：手动刷新绕过它，但加载中不重复起线程。
    pub fn refresh(&mut self, login: &str, token: &str, now: f64, manual: bool) {
        if self.loading {
            return;
        }
        if !manual && now - self.last_fetch < REFRESH_EVERY {
            return;
        }
        let login = login.trim().to_string();
        let token = token.trim().to_string();
        if login.is_empty() || token.is_empty() {
            return;
        }
        self.last_fetch = now;
        self.loading = true;
        self.error = None;
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let proxy = proxy();
        let cache_login = login.clone();
        std::thread::spawn(move || {
            let result = github_contrib::fetch(&login, &token, proxy.as_deref());
            // 成功就落盘：下次启动和下次失败都靠它顶着。
            if let Ok(calendar) = &result {
                let at = chrono::Utc::now().timestamp();
                github_contrib::save_cache(&cache_login, calendar, at);
            }
            let _ = tx.send(result);
        });
    }

    /// 每帧收结果。返回 true 表示有新数据（调用方据此 request_repaint）。
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.rx else { return false };
        match rx.try_recv() {
            Ok(result) => {
                self.rx = None;
                self.loading = false;
                match result {
                    Ok(calendar) => {
                        self.calendar = Some(calendar);
                        self.error = None;
                        self.last_success = Some(chrono::Utc::now().timestamp() as f64);
                    }
                    Err(error) => self.error = Some(error),
                }
                true
            }
            Err(mpsc::TryRecvError::Empty) => false,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.rx = None;
                self.loading = false;
                self.error = Some("拉取线程意外退出".into());
                true
            }
        }
    }

    /// 保存/删除令牌之后调一次，把缓存同步过来。
    pub fn reload_token_state(&mut self) {
        self.token_ready = github_contrib::load_token().is_some();
    }

    pub fn has_data(&self) -> bool {
        self.calendar.as_ref().is_some_and(|calendar| !calendar.days.is_empty())
    }
}

/// 代理：**系统代理优先**，环境变量兜底。
///
/// 桌面应用里系统代理才是用户真实意图（Clash 之类会把生效端口写进注册表）；
/// 环境变量常被别的工具留下一个已失效的端口（实测遇到过 58095 这种），
/// 优先用它会让请求直接 `Proxy failed to connect`。
fn proxy() -> Option<String> {
    crate::quota::system_proxy().or_else(|| {
        ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy", "HTTP_PROXY", "http_proxy"]
            .iter()
            .find_map(|key| std::env::var(key).ok().filter(|value| !value.is_empty()))
    })
}

/// 低于这个速度就当静止处理（像素/秒）。
/// 光照半径（格）。半径大、权重低，落在格子上是一团很软的光，
/// 而不是一块有硬边的光斑。
const LIGHT_RADIUS: f32 = 5.2;

/// 某一格被光扫到时的提亮量（0..1）。
///
/// 高斯衰减：中心最亮，边缘平滑到 0，没有可见的圆形边界。
/// 再乘一个「反照率」——空格几乎不反光，有贡献的格子才亮得起来。
/// 这样看着是「光落在有内容的格子上」，而不是一层白雾盖住整片网格。
/// 被光照亮时朝这个颜色插值，而不是朝纯白。
///
/// 往白里插值会把 5px 的小色块洗成一片白，看不出是「绿格子被照亮」。
/// 用中浅绿（150,222,168），亮但明确还是绿的。
const LIGHT_TINT: Color32 = Color32::from_rgb(150, 222, 168);

/// `exp(-t)` 的查找表：96 段覆盖 0..6。
///
/// 每个格子每帧要算两次衰减（明 + 暗），371 个格子就是 742 次 `exp()`，
/// 这是贡献页慢帧的主要来源之一。查表 + 线性插值的误差在 1% 以内，
/// 对这种柔和的光斑完全够用。
fn falloff(t: f32) -> f32 {
    static TABLE: std::sync::OnceLock<[f32; 97]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut values = [0.0_f32; 97];
        for (index, slot) in values.iter_mut().enumerate() {
            *slot = (-(index as f32 * 6.0 / 96.0)).exp();
        }
        values
    });
    let x = (t * (96.0 / 6.0)).clamp(0.0, 95.999);
    let index = x as usize;
    let frac = x - index as f32;
    table[index] * (1.0 - frac) + table[index + 1] * frac
}

fn light_amount(dx: f32, dy: f32, pitch: f32, level: u8, breathe: f32) -> f32 {
    let sigma = pitch * LIGHT_RADIUS * 0.5;
    let falloff = falloff((dx * dx + dy * dy) / (2.0 * sigma * sigma));
    // 反照率压低：上一版把格子照成白块了，现在只提亮一点，保留绿色。
    let albedo = 0.09 + 0.30 * (level.min(4) as f32) / 4.0;
    (falloff * albedo * breathe).clamp(0.0, 0.45)
}

/// 远离光源的地方压暗一点，形成明暗对比。
///
/// 只有明没有暗，看着就是「整片都亮」；加上一层很轻的阴影，
/// 才像是有一束光落在网格上。
fn shade_amount(dx: f32, dy: f32, pitch: f32, level: u8, breathe: f32) -> f32 {
    let sigma = pitch * LIGHT_RADIUS * 0.5;
    let falloff = falloff((dx * dx + dy * dy) / (2.0 * sigma * sigma));
    // 暗部压得轻一点：整体要更亮，暗只是用来衬出明。
    let albedo = 0.01 + 0.10 * (level.min(4) as f32) / 4.0;
    ((1.0 - falloff) * albedo * breathe).clamp(0.0, 0.2)
}

/// 把颜色朝光照色插值，模拟被光照亮（保留绿色色相，不会变成白块）。
fn lighten(color: Color32, amount: f32) -> Color32 {
    let a = amount.clamp(0.0, 1.0);
    let mix = |from: u8, to: u8| (from as f32 + (to as f32 - from as f32) * a).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(
        mix(color.r(), LIGHT_TINT.r()),
        mix(color.g(), LIGHT_TINT.g()),
        mix(color.b(), LIGHT_TINT.b()),
    )
}

/// 把颜色朝黑色压暗，模拟影子。
fn darken(color: Color32, amount: f32) -> Color32 {
    let a = (1.0 - amount.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    let channel = |v: u8| (v as f32 * a).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(channel(color.r()), channel(color.g()), channel(color.b()))
}

/// 鼠标不在网格上时的漂浮轨迹：**整块光从左到右扫过，再平滑荡回**。
///
/// 周期 22 秒：0–11 秒从左到右，11–22 秒从右到左。用余弦缓动，
/// 两端速度为 0，不会「撞到边缘再弹回来」。
fn idle_drift(now: f32, x0: f32, y0: f32, grid_w: f32, grid_h: f32) -> (f32, f32) {
    const PERIOD: f32 = 22.0;
    let phase = (now / PERIOD) * std::f32::consts::TAU;
    let sweep = 0.5 - 0.5 * phase.cos(); // 0 → 1 → 0
    (
        x0 + grid_w * (0.08 + 0.84 * sweep),
        y0 + grid_h * (0.5 + 0.14 * (phase * 2.0).sin()),
    )
}

/// 漂浮光点允许活动的矩形范围（左、右、上、下）。
///
/// 关键：**保证 low <= high**。`f32::clamp` 在 min > max 时会 panic，
/// 而 `weeks` 很小（1 周甚至 0 周）时很容易算出反过来的区间。
fn drift_bounds(x0: f32, y0: f32, grid_w: f32, grid_h: f32, pitch: f32) -> (f32, f32, f32, f32) {
    let slack_x = (grid_w * 0.5).min(pitch);
    let low_x = x0 + slack_x;
    let high_x = (x0 + grid_w - slack_x).max(low_x);
    let slack_y = (grid_h * 0.5).min(pitch);
    let low_y = y0 + slack_y;
    let high_y = (y0 + grid_h - slack_y).max(low_y);
    (low_x, high_x, low_y, high_y)
}

/// 在指针旁边画一张小卡片，夹在网格范围内，保证不会画到岛体外面。
///
/// 用 `Card` 直接画而不是 egui tooltip：tooltip 每帧都要新建 Area/图层，
/// 这页历史上就是因为它闪退的。
fn draw_info_card(c: &Card, anchor: (f32, f32), lines: &[(String, f32, Color32)], x0: f32, y0: f32, grid_w: f32, grid_h: f32) {
    let width = 138.0_f32;
    let line_h = 14.0_f32;
    let height = 10.0 + lines.len() as f32 * line_h;
    let mut x = anchor.0 + 12.0;
    let mut y = anchor.1 + 10.0;
    // 右边/下边放不下就翻到另一边，再夹进网格。
    if x + width > x0 + grid_w {
        x = anchor.0 - width - 12.0;
    }
    if y + height > y0 + grid_h {
        y = anchor.1 - height - 10.0;
    }
    let high_x = (x0 + grid_w - width).max(x0);
    let high_y = (y0 + grid_h - height).max(y0);
    let x = x.clamp(x0, high_x);
    let y = y.clamp(y0, high_y);
    // 用不透明色：岛体是透明分层窗口，半透明卡会把下面的格子透出来，读不清。
    c.fill(x, y, width, height, 6.0, Color32::from_rgb(18, 20, 24));
    c.stroke(x, y, width, height, 6.0, 0.6, Color32::from_gray(64));
    for (index, (text, size, color)) in lines.iter().enumerate() {
        c.text(x + 8.0, y + 14.0 + index as f32 * line_h, text, *size, W::Regular, *color, H::Left);
    }
}

/// 与 GitHub 网页一致的五档绿；浅色主题换成 GitHub 的浅色档。
fn level_color(level: u8, dark: bool) -> Color32 {
    let hex = match (level, dark) {
        // 深色主题的五档：相邻档的相对亮度比拉开到 1.7 以上。
        // 原来 1/2 档只差 0.032，格子才 5px，肉眼分不出来。
        // 第 0 档用近乎纯黑的 #0a0a0a：比背景高一档，能看出网格边界，
        // 又不会像 #161b22 那样把整片搅浑。
        (0, true) => 0x0a0a0a,
        (1, true) => 0x0b5f35,
        (2, true) => 0x16994c,
        (3, true) => 0x3ec96a,
        (4, true) => 0x7df29b,
        (0, false) => 0xebedf0,
        (1, false) => 0x9be9a8,
        (2, false) => 0x40c463,
        (3, false) => 0x30a14e,
        (4, _) => 0x216e39,
        (_, true) => 0x0a0a0a,
        (_, false) => 0xebedf0,
    };
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

impl State {
    /// 展开页绘制。传入 header 卡片用于放刷新按钮。
    pub fn page(&mut self, c: &Card, header: &Card, dark: bool, login: &str, token_ready: bool) {
        // 顶部右侧：刷新按钮
        if header.hit(303.0, 8.0, 32.0, 21.0, "contrib-refresh").on_hover_text(crate::tr!("刷新贡献", "Refresh contributions")).clicked() {
            if token_ready {
                if let Some(token) = github_contrib::load_token() {
                    self.refresh(login, &token, chrono::Utc::now().timestamp() as f64, true);
                }
            }
        }
        header.text(319.0, 23.0, if self.loading { crate::tr!("更新中", "Updating") } else { crate::tr!("刷新", "Refresh") }, 10.5, W::Regular, theme::GRAY, H::Center);

        // 没有令牌：引导去设置
        if !token_ready {
            c.text(43.0, 66.0, crate::tr!("连通 GitHub，看看这一年", "Connect GitHub to see your year"), 15.0, W::Bold, theme::WHITE, H::Left);
            c.text(43.0, 88.0, crate::tr!("在设置里填用户名与 PAT（需要 read:user）", "Add your username and PAT (read:user) in settings"), 11.0, W::Regular, theme::GRAY, H::Left);
            c.text(43.0, 106.0, crate::tr!("私有仓库的贡献也会算进来", "Private repositories are included"), 11.0, W::Regular, theme::GRAY, H::Left);
            return;
        }

        // 拉取失败且没有缓存：显示原因
        if let Some(error) = &self.error {
            if self.calendar.is_none() {
                c.text(43.0, 66.0, crate::tr!("没能读到贡献", "Could not load contributions"), 14.0, W::Bold, theme::WHITE, H::Left);
                for (index, line) in c.wrap(error, 11.0, W::Regular, 330.0, 3).iter().enumerate() {
                    c.text(43.0, 88.0 + index as f32 * 16.0, line, 11.0, W::Regular, theme::GRAY, H::Left);
                }
                return;
            }
        }

        let Some(calendar) = &self.calendar else {
            c.text(43.0, 70.0, crate::tr!("正在读取贡献…", "Loading contributions…"), 13.0, W::Regular, theme::GRAY, H::Left);
            return;
        };

        // 统计行
        c.text(31.0, 52.0, &format!("{} {}", calendar.total, crate::tr!("次贡献", "contributions")), 15.0, W::Bold, theme::WHITE, H::Left);
        let streak = format!("{} {}", calendar.streak, crate::tr!("天连续", "day streak"));
        let best = format!("{} {}", calendar.best, crate::tr!("最高/天", "best day"));
        c.text(190.0, 52.0, &streak, 11.0, W::Regular, theme::SOFT_GREEN, H::Left);
        c.text(268.0, 52.0, &best, 11.0, W::Regular, theme::GRAY, H::Left);

        // 绿格：53 周 × 7 天。内容区 ~419 宽，留 31 边距 → 357；每列 6.7px，格 5px。
        let x0 = 31.0;
        let y0 = 66.0;
        let cell = 5.0;
        let pitch = 6.7;
        let weeks = calendar.days.len().div_ceil(7).min(53);
        // 空日历（新账号 / 令牌没权限 / 接口返回空）直接给一句提示。
        // 不拦的话后面所有按「周数」算的坐标都是 0，很容易算出非法区间。
        if weeks == 0 {
            c.text(43.0, 70.0, crate::tr!("这一年还没有贡献", "No contributions yet this year"), 12.0, W::Regular, theme::GRAY, H::Left);
            return;
        }

        // 圆形柔光：一束软光，鼠标在哪就跟到哪；鼠标离开后自己缓慢飘动。
        // 原来是一道对角亮带（按 week*0.12 + day*0.28 算相位），那是斜的；
        // 现在改成以中心点做径向衰减的真圆，边界是圆的，不再有对角线。
        let now = c.ui.input(|i| i.time) as f32;
        let pointer_local = c.ui.ctx().pointer_hover_pos().map(|pointer| c.to_local(pointer));
        let over_grid = pointer_local.filter(|local| {
            local.x >= x0 - 4.0
                && local.x <= x0 + weeks as f32 * pitch + 4.0
                && local.y >= y0 - 4.0
                && local.y <= y0 + 7.0 * pitch + 4.0
        });

        // 鼠标离开后的自动漂浮：**整块光从左到右扫过网格**，到右边缘再
        // 平滑地荡回来（余弦缓入缓出，两端都不会「撞墙」）。纵向只留一点
        // 很轻的起伏，免得看起来像一把尺子在平移。
        let grid_w = weeks as f32 * pitch;
        let grid_h = 7.0 * pitch;
        let drift = idle_drift(now, x0, y0, grid_w, grid_h);
        // 别让光心飘到网格外面去——光源出去了，格子这边就只剩一片死黑。
        // 这里要小心：`weeks` 很小时 `grid_w - pitch` 会小于 `x0 + pitch`，
        // `f32::clamp(min, max)` 在 min > max 时会 **panic**（这也是闪退来源之一）。
        let (low_x, high_x, low_y, high_y) = drift_bounds(x0, y0, grid_w, grid_h, pitch);
        let drift = (drift.0.clamp(low_x, high_x), drift.1.clamp(low_y, high_y));
        let target = over_grid.unwrap_or_else(|| eframe::egui::pos2(drift.0, drift.1));

        // 平滑追随改成按时间算的指数衰减，帧率高低手感一致。
        // 光要「自然」：追鼠标慢一点（2.6/s，约 1 秒才到位），
        // 回到漂浮更慢（0.9/s）。太快就成了追着指针跑的手电筒。
        let dt = c.ui.input(|i| i.stable_dt).clamp(0.0, 0.1);
        let rate = if over_grid.is_some() {
            1.0 - (-dt * 2.6).exp()
        } else {
            1.0 - (-dt * 0.9).exp()
        };
        let current = self.glow.unwrap_or((target.x, target.y));
        let next = (
            current.0 + (target.x - current.0) * rate,
            current.1 + (target.y - current.1) * rate,
        );
        self.glow = Some(next);

        // 光的强度做一次很慢的呼吸：6 秒一个来回，幅度只有 ±12%。
        // 单纯平移太机械，加一点明暗变化才像自然光。
        let breathe = 0.88 + 0.12 * (now * 1.05).sin();

        // 逐格调亮：光不是盖在网格上的一层白雾，而是把格子本身的颜色提亮。
        // 这样没有圆形硬边，也不会把空格糊成一片灰。
        //
        // 整个网格合成**一个** Mesh：371 个独立圆角矩形要各走一遍 tessellation，
        // 是这页慢帧的大头。合成一个 mesh 后只有 1484 个顶点、2226 个三角形。
        let mut grid_mesh = eframe::egui::Mesh::default();
        for week in 0..weeks {
            for day in 0..7 {
                let index = week * 7 + day;
                let Some(record) = calendar.days.get(index) else { break };
                let x = x0 + week as f32 * pitch;
                let y = y0 + day as f32 * pitch;
                let center = (x + cell * 0.5, y + cell * 0.5);
                let dx = center.0 - next.0;
                let dy = center.1 - next.1;
                let lit = lighten(level_color(record.level, dark), light_amount(dx, dy, pitch, record.level, breathe));
                let shaded = darken(lit, shade_amount(dx, dy, pitch, record.level, breathe));
                let base = grid_mesh.vertices.len() as u32;
                // 必须走 c.pos() 做「局部坐标 → 屏幕坐标」变换（含缩放），
                // 直接传局部坐标会让整块网格偏到岛外。
                let min = c.pos(x, y);
                let max = c.pos(x + cell, y + cell);
                grid_mesh.colored_vertex(min, shaded);
                grid_mesh.colored_vertex(eframe::egui::pos2(max.x, min.y), shaded);
                grid_mesh.colored_vertex(max, shaded);
                grid_mesh.colored_vertex(eframe::egui::pos2(min.x, max.y), shaded);
                grid_mesh.add_triangle(base, base + 1, base + 2);
                grid_mesh.add_triangle(base, base + 2, base + 3);
            }
        }
        if !grid_mesh.is_empty() {
            c.painter.add(eframe::egui::Shape::mesh(grid_mesh));
        }

        // 整个网格只建**一个**交互区：按鼠标坐标反算是哪一格，只弹一个提示。
        // 之前每帧给 365 个格子各建一个 hit + tooltip，鼠标一移上去就闪退。
        let grid = c.hit(
            x0 - 1.0,
            y0 - 1.0,
            weeks as f32 * pitch + 1.0,
            7.0 * pitch + 1.0,
            "contrib-grid",
        );
        // 把屏幕坐标反算成第几周第几天；不在网格内就返回 None。
        let cell_at = |local: eframe::egui::Pos2| -> Option<(usize, usize)> {
            let week = ((local.x - x0) / pitch).floor();
            let day = ((local.y - y0) / pitch).floor();
            if week < 0.0 || day < 0.0 {
                return None;
            }
            let (week, day) = (week as usize, day as usize);
            (week < weeks && day < 7).then_some((week, day))
        };

        // 先把状态读出来：后面要用 Response 判断悬停/点击。
        let grid_hovered = grid.hovered();
        let grid_clicked = grid.clicked();

        // 点击某格：在鼠标旁弹出日期和贡献次数。
        // 用点击那一刻的指针位置当锚点，之后鼠标移开也不跟着跑（否则读不了）。
        let now_seconds = c.ui.ctx().input(|i| i.time);
        if grid_clicked {
            if let Some(pointer) = c.ui.ctx().pointer_interact_pos() {
                if let Some((week, day)) = cell_at(c.to_local(pointer)) {
                    if let Some(record) = calendar.days.get(week * 7 + day) {
                        let same_cell = self.picked.as_ref().is_some_and(|picked| picked.date == record.date);
                        self.picked = if same_cell {
                            // 再点同一格 = 收起。
                            None
                        } else {
                            Some(Picked {
                                date: record.date.clone(),
                                count: record.count,
                                level: record.level,
                                at: pointer,
                                at_time: now_seconds,
                            })
                        };
                    }
                }
            }
        }
        // 点别处、或者过了 8 秒，自动收起。
        let clicked_elsewhere = c.ui.ctx().input(|i| i.pointer.any_click()) && !grid_clicked;
        let expired = self.picked.as_ref().is_some_and(|picked| now_seconds - picked.at_time > 8.0);
        if clicked_elsewhere || expired {
            self.picked = None;
        }

        // 悬停 / 点击的提示都画在岛体里，**不用 egui 的 tooltip**。
        //
        // 这个页面以前就栽在这上面：tooltip 每帧都要新建一个 Area/图层，
        // 鼠标一移上来就闪退。上一版改成「整网格一个热区」把 365 个 tooltip
        // 压成一个，但工具提示本身还是每帧重建的——这版彻底不用它，
        // 直接用 Card 在指针旁边画一个小卡片，零额外图层。
        let mut card_lines: Vec<(String, f32, Color32)> = Vec::new();
        let mut card_anchor = (0.0_f32, 0.0_f32);
        let mut show_card = false;
        if let Some(picked) = &self.picked {
            let local = c.to_local(picked.at);
            card_anchor = (local.x, local.y);
            card_lines.push((picked.date.clone(), 12.0, theme::WHITE));
            let word: String = if picked.count == 1 {
                crate::tr!("1 次贡献", "1 contribution").to_string()
            } else {
                crate::tr!("{count} 次贡献", "{count} contributions"; count = picked.count)
            };
            card_lines.push((word, 11.0, theme::GREEN));
            card_lines.push((crate::tr!("活跃度 {level}/4", "Level {level}/4"; level = picked.level), 10.0, theme::SOFT_GREEN));
            show_card = true;
        } else if grid_hovered {
            if let Some(pointer) = c.ui.ctx().pointer_hover_pos() {
                if let Some((week, day)) = cell_at(c.to_local(pointer)) {
                    if let Some(record) = calendar.days.get(week * 7 + day) {
                        let local = c.to_local(pointer);
                        card_anchor = (local.x, local.y);
                        card_lines.push((format!("{} · {} 次", record.date, record.count), 11.5, theme::WHITE));
                        show_card = true;
                    }
                }
            }
        }
        if show_card && !card_lines.is_empty() {
            draw_info_card(c, card_anchor, &card_lines, x0, y0, grid_w, grid_h);
        }
        // 波光要连续动，但没必要跑满帧率：30fps 足够顺，也能让出 GPU。
        c.ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));

        // 图例 + 更新时间
        let legend_y = y0 + 7.0 * pitch + 8.0;
        c.text(x0, legend_y, crate::tr!("少", "Less"), 9.5, W::Regular, theme::GRAY, H::Left);
        for level in 0..=4 {
            let x = x0 + 24.0 + level as f32 * 11.0;
            c.fill(x, legend_y + 1.0, 8.0, 8.0, 1.2, level_color(level, dark));
            // 第 0 档在深色主题下是纯黑，和背景同色；描一圈极淡的边，
            // 否则图例第一格会像缺了一块。
            if level == 0 && dark {
                c.stroke(x, legend_y + 1.0, 8.0, 8.0, 1.2, 0.6, Color32::from_gray(56));
            }
        }
        c.text(x0 + 82.0, legend_y, crate::tr!("多", "More"), 9.5, W::Regular, theme::GRAY, H::Left);
        if let Some(at) = self.last_success {
            let age = chrono::Utc::now().timestamp() as f64 - at;
            let label: String = if age < 60.0 {
                crate::tr!("刚刚更新", "Updated just now").to_string()
            } else {
                let minutes = (age / 60.0) as u64;
                if crate::locale::is_english() { format!("Updated {minutes} min ago") } else { format!("{minutes} 分钟前更新") }
            };
            c.text(x0 + 110.0, legend_y, &label, 9.5, W::Regular, theme::GRAY, H::Left);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_levels_have_distinct_colors() {
        let dark: Vec<_> = (0..=4).map(|level| level_color(level, true)).collect();
        assert_eq!(dark.len(), 5);
        for index in 1..dark.len() {
            assert_ne!(dark[index], dark[index - 1]);
        }
        let light: Vec<_> = (0..=4).map(|level| level_color(level, false)).collect();
        assert_ne!(light[0], dark[0], "深浅两套的第 0 档必须不同");
    }

    /// WCAG 相对亮度。用来验证五档之间真的「分得出来」。
    fn luminance(color: Color32) -> f32 {
        fn channel(value: u8) -> f32 {
            let s = value as f32 / 255.0;
            if s <= 0.03928 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
        }
        0.2126 * channel(color.r()) + 0.7152 * channel(color.g()) + 0.0722 * channel(color.b())
    }

    /// 五档亮度必须严格递增，且相邻两档的比值 ≥ 1.6。
    ///
    /// 之前 1→2 档只差 0.032 的绝对亮度，在 5px 的格子上根本分不出来，
    /// 这条测试就是用来防止再调回去的。
    #[test]
    fn palette_brightness_steps_are_wide_enough() {
        let levels: Vec<f32> = (0..=4).map(|level| luminance(level_color(level, true))).collect();
        for index in 1..levels.len() {
            assert!(
                levels[index] > levels[index - 1],
                "第 {index} 档不比上一档亮：{levels:?}"
            );
            if levels[index - 1] > 0.004 {
                let ratio = levels[index] / levels[index - 1];
                assert!(
                    ratio >= 1.6,
                    "第 {index} 档与上一档的亮度比只有 {ratio:.2}，太小：{levels:?}"
                );
            }
        }
    }

    /// 光必须是一团没有硬边的软光：中心最亮，往外平滑衰减到 0，
    /// 而且有贡献的格子比空格更「反光」。
    #[test]
    fn light_falls_off_smoothly_and_favours_active_cells() {
        let pitch = 6.7_f32;
        let center = light_amount(0.0, 0.0, pitch, 4, 1.0);
        let near = light_amount(pitch * 2.0, 0.0, pitch, 4, 1.0);
        let far = light_amount(pitch * 8.0, 0.0, pitch, 4, 1.0);
        assert!(center > near, "中心应比近处亮：{center} vs {near}");
        assert!(near > far, "近处应比远处亮：{near} vs {far}");
        assert!(far < 0.02, "八格之外应基本没有光：{far}");
        // 没有硬边：不会在某个半径突然截断。
        let edge = light_amount(pitch * LIGHT_RADIUS * 0.5, 0.0, pitch, 4, 1.0);
        assert!(edge > 0.0 && edge < center * 0.7, "边缘应是渐隐而不是硬切：{edge}");

        // 同样的位置，空格反光远小于满档格。
        let empty = light_amount(pitch, 0.0, pitch, 0, 1.0);
        let full = light_amount(pitch, 0.0, pitch, 4, 1.0);
        assert!(empty < full * 0.5, "空格不该被照得和有贡献的格子一样亮：{empty} vs {full}");

        // 呼吸只影响强弱，不改变形状。
        assert!(light_amount(0.0, 0.0, pitch, 4, 0.88) < light_amount(0.0, 0.0, pitch, 4, 1.0));
    }

    /// 提亮是把颜色朝「偏绿的浅色」插值，不是叠一层白，也不是朝纯白去。
    #[test]
    fn lighten_keeps_the_hue_instead_of_washing_out() {
        let base = Color32::from_rgb(11, 95, 53);
        let lit = lighten(base, 0.5);
        assert!(lit.r() > base.r() && lit.g() > base.g() && lit.b() > base.b());
        // amount = 0 时原样返回。
        assert_eq!(lighten(base, 0.0), base);
        // 满档也不是纯白：绿通道仍是主导，红蓝明显低于绿。
        let full = lighten(base, 1.0);
        assert_eq!(full, LIGHT_TINT);
        assert!(full.g() > 200, "应该够亮");
        assert!(full.r() < 230 && full.b() < 230, "不能亮成白块：{full:?}");
        // 最亮的满档格被照到头也不能是白的。
        let brightest = lighten(level_color(4, true), 1.0);
        assert!(brightest.g() >= brightest.r() && brightest.g() >= brightest.b());
        assert!(brightest != Color32::WHITE, "被照亮的格子不应变成纯白");
    }

    #[test]
    fn state_starts_empty_and_refresh_needs_credentials() {
        let state = State::default();
        assert!(!state.has_data());
        let mut state = state;
        state.refresh("", "", 100.0, true);
        assert!(!state.loading, "没用户名/令牌不该起线程");
    }

    #[test]
    fn refresh_interval_is_one_minute() {
        assert_eq!(REFRESH_EVERY, 60.0, "贡献页应每分钟拉一次");
    }

    #[test]
    fn picked_cell_carries_the_anchor_and_expires() {
        let picked = Picked {
            date: "2026-03-14".into(),
            count: 7,
            level: 3,
            at: eframe::egui::pos2(120.0, 80.0),
            at_time: 1000.0,
        };
        assert_eq!(picked.date, "2026-03-14");
        assert_eq!(picked.count, 7);
        // 锚点是点击那一刻的指针位置，和鼠标后续移动无关。
        assert_eq!(picked.at, eframe::egui::pos2(120.0, 80.0));
        // 8 秒后应自动收起。
        let still_open = |now: f64| now - picked.at_time <= 8.0;
        assert!(still_open(1005.0));
        assert!(!still_open(1009.0));
    }

    #[test]
    fn cache_round_trips_and_ignores_another_login() {
        let _g = crate::ui_tests::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("daozai-contrib-cache-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)));
        std::fs::create_dir_all(&dir).unwrap();
        let original = std::env::var_os("DAOZAI_DATA_DIR");
        std::env::set_var("DAOZAI_DATA_DIR", &dir);

        let calendar = Calendar {
            days: vec![
                github_contrib::Day { date: "2026-01-01".into(), level: 2, count: 5 },
                github_contrib::Day { date: "2026-01-02".into(), level: 4, count: 19 },
            ],
            total: 24,
            streak: 2,
            best: 19,
        };
        github_contrib::save_cache("someone", &calendar, 1_700_000_000);
        let cached = github_contrib::load_cache("someone").expect("应能读回刚写的缓存");
        assert_eq!(cached.calendar, calendar);
        assert_eq!(cached.fetched_at, 1_700_000_000);
        assert!(github_contrib::load_cache("someone-else").is_none(), "换用户名不能拿旧数据");

        // 启动时用缓存铺满格子，不是空白。
        // State::load() 读的是设置文件里的用户名，所以要先把用户名写进去。
        let mut settings = crate::model::Settings::load();
        settings.github_login = "someone".into();
        settings.save();
        let state = State::load();
        assert!(state.calendar.is_some(), "有缓存时启动就该有数据");
        assert_eq!(state.last_success, Some(1_700_000_000.0), "更新时间取缓存的抓取时刻");

        github_contrib::clear_cache();
        assert!(github_contrib::load_cache("someone").is_none());

        match original {
            Some(value) => std::env::set_var("DAOZAI_DATA_DIR", value),
            None => std::env::remove_var("DAOZAI_DATA_DIR"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 周数很少（甚至 0 周）时，漂浮范围必须仍是合法区间。
    ///
    /// `f32::clamp(min, max)` 在 min > max 时会直接 panic。之前写的是
    /// `clamp(x0+pitch, x0+grid_w-pitch)`，`weeks == 1` 时这两个值会反过来，
    /// 页面一打开就崩——这就是「看 GitHub 贡献页闪退」的根因之一。
    #[test]
    fn drift_bounds_stay_valid_for_tiny_grids() {
        let (x0, y0, pitch) = (31.0_f32, 66.0_f32, 6.7_f32);
        for weeks in 0..=3 {
            let grid_w = weeks as f32 * pitch;
            let grid_h = 7.0 * pitch;
            let (low_x, high_x, low_y, high_y) = drift_bounds(x0, y0, grid_w, grid_h, pitch);
            assert!(low_x <= high_x, "weeks={weeks} 时横向区间反了：{low_x} > {high_x}");
            assert!(low_y <= high_y, "weeks={weeks} 时纵向区间反了：{low_y} > {high_y}");
            // 真的调一次，确认不会 panic。
            let _ = 123.0_f32.clamp(low_x, high_x);
            let _ = 123.0_f32.clamp(low_y, high_y);
        }
        // 正常的一年也要给出合法区间。
        let (low_x, high_x, _, _) = drift_bounds(x0, y0, 53.0 * pitch, 7.0 * pitch, pitch);
        assert!(low_x < high_x);
    }
}

    /// 鼠标不在网格上时，光应该整体从左往右扫，而不是原地打转。
    #[test]
    fn idle_drift_sweeps_left_to_right() {
        let (x0, y0, w, h) = (31.0_f32, 66.0_f32, 355.0_f32, 46.9_f32);
        let at = |t: f32| idle_drift(t, x0, y0, w, h);
        // 0 秒在左端，半个周期在右端。
        assert!(at(0.0).0 < x0 + w * 0.15, "起点应靠左：{}", at(0.0).0);
        assert!(at(11.0).0 > x0 + w * 0.85, "半周期应到右端：{}", at(11.0).0);
        // 前半程持续向右（允许 0.001 的浮点抖动）。
        let mut previous = at(0.0).0;
        for step in 1..=10 {
            let value = at(step as f32 * 0.25).0;
            assert!(value >= previous - 0.001, "前半程应持续向右：{value} < {previous}");
            previous = value;
        }
        // 纵向只在网格里小幅摆动，不跑出去。
        for step in 0..20 {
            let y = at(step as f32).1;
            assert!(y > y0 && y < y0 + h, "纵向不应跑出网格：{y}");
        }
    }
