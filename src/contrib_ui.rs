//! GitHub 贡献绿格页面：状态、后台拉取与绘制。
//!
//! 数据层在 `github_contrib`（GraphQL + 五档解析），这里只管界面：
//! - 自动每小时拉一次（token 在凭据管理器里，不在设置文件）
//! - 2026 年的五档绿，深色/浅色两套配色
//! - 未配置 / 加载中 / 失败 / 有数据四种状态都能显示，不静默空白

use std::sync::mpsc;
use std::time::Duration;

use eframe::egui::Color32;

use crate::github_contrib::{self, Calendar};
use crate::paint::{Card, H};
use crate::theme::W;
use crate::theme;

/// 自动刷新间隔（秒）。贡献一天才变一次，1 小时足够。
const REFRESH_EVERY: f64 = 3600.0;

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
}

impl State {
    pub fn load() -> Self {
        let login = crate::model::Settings::load().github_login;
        Self { login_input: login, token_ready: github_contrib::load_token().is_some(), ..Default::default() }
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
        std::thread::spawn(move || {
            let result = github_contrib::fetch(&login, &token, proxy.as_deref());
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

/// 与 GitHub 网页一致的五档绿；浅色主题换成 GitHub 的浅色档。
fn level_color(level: u8, dark: bool) -> Color32 {
    let hex = match (level, dark) {
        (0, true) => 0x161b22,
        (1, true) => 0x0e4429,
        (2, true) => 0x006d32,
        (3, true) => 0x26a641,
        (4, true) => 0x39d353,
        (0, false) => 0xebedf0,
        (1, false) => 0x9be9a8,
        (2, false) => 0x40c463,
        (3, false) => 0x30a14e,
        (4, _) => 0x216e39,
        (_, true) => 0x161b22,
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

        // 波光粼粼：一道对角亮带随时间从左下扫到右上。
        // 用 egui 的连续时间（不是帧数），窗口掉帧也不会忽快忽慢。
        let now = c.ui.input(|i| i.time) as f32;
        let span = weeks as f32 * 0.12 + 7.0 * 0.28;
        let sweep = (now * 1.15) % (span + 2.2) - 1.1;

        for week in 0..weeks {
            for day in 0..7 {
                let index = week * 7 + day;
                let Some(record) = calendar.days.get(index) else { break };
                let x = x0 + week as f32 * pitch;
                let y = y0 + day as f32 * pitch;
                c.fill(x, y, cell, cell, 1.2, level_color(record.level, dark));
                // 亮带经过时叠一层白光：平方衰减，边缘柔和。
                let phase = week as f32 * 0.12 + day as f32 * 0.28;
                let glow = (1.0 - (phase - sweep).abs() / 1.0).max(0.0);
                if glow > 0.01 {
                    let alpha = (glow * glow * 0.30 * 255.0) as u8;
                    c.fill(x, y, cell, cell, 1.2, Color32::from_white_alpha(alpha));
                }
            }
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
        if grid.hovered() {
            if let Some(pointer) = c.ui.ctx().pointer_hover_pos() {
                let local = c.to_local(pointer);
                let week = ((local.x - x0) / pitch).floor();
                let day = ((local.y - y0) / pitch).floor();
                if week >= 0.0 && day >= 0.0 {
                    let (week, day) = (week as usize, day as usize);
                    if week < weeks && day < 7 {
                        if let Some(record) = calendar.days.get(week * 7 + day) {
                            grid.on_hover_text(format!("{} · {} 次", record.date, record.count));
                        }
                    }
                }
            }
        }
        // 波光要连续动，请求下一帧。
        c.ui.ctx().request_repaint();

        // 图例 + 更新时间
        let legend_y = y0 + 7.0 * pitch + 8.0;
        c.text(x0, legend_y, crate::tr!("少", "Less"), 9.5, W::Regular, theme::GRAY, H::Left);
        for level in 0..=4 {
            let x = x0 + 24.0 + level as f32 * 11.0;
            c.fill(x, legend_y + 1.0, 8.0, 8.0, 1.2, level_color(level, dark));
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

    #[test]
    fn state_starts_empty_and_refresh_needs_credentials() {
        let state = State::default();
        assert!(!state.has_data());
        let mut state = state;
        state.refresh("", "", 100.0, true);
        assert!(!state.loading, "没用户名/令牌不该起线程");
    }
}
