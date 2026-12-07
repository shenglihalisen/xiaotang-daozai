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
    /// 圆形柔光的中心（网格局部坐标）。鼠标在网格上时追鼠标，
    /// 离开后按李萨如曲线自己飘。存成状态是为了平滑，不会「闪一下」。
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

/// 与 GitHub 网页一致的五档绿；浅色主题换成 GitHub 的浅色档。
fn level_color(level: u8, dark: bool) -> Color32 {
    let hex = match (level, dark) {
        // 没有贡献的格子用纯黑：岛体本身就是黑的，深灰小方块看着像一层脏的网格。
        (0, true) => 0x000000,
        (1, true) => 0x0e4429,
        (2, true) => 0x006d32,
        (3, true) => 0x26a641,
        (4, true) => 0x39d353,
        (0, false) => 0xebedf0,
        (1, false) => 0x9be9a8,
        (2, false) => 0x40c463,
        (3, false) => 0x30a14e,
        (4, _) => 0x216e39,
        (_, true) => 0x000000,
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

        // 鼠标离开时的自动漂浮：两组正弦叠一个高频小分量，轨迹不重复，
        // 也不会像纯正弦那样一段一段「顶着边界走」，看着更像水光在游。
        let grid_w = weeks as f32 * pitch;
        let grid_h = 7.0 * pitch;
        let drift = (
            x0 + grid_w * (0.5
                + 0.40 * (now * 0.17).sin()
                + 0.09 * (now * 0.53 + 2.1).sin()),
            y0 + grid_h * (0.5
                + 0.34 * (now * 0.23 + 1.3).cos()
                + 0.08 * (now * 0.61 + 0.7).cos()),
        );
        // 别让光心飘到网格外面去——光源出去了，格子这边就只剩一片死黑。
        let drift = (
            drift.0.clamp(x0 + pitch, x0 + grid_w - pitch),
            drift.1.clamp(y0 + pitch, y0 + grid_h - pitch),
        );
        let target = over_grid.unwrap_or_else(|| eframe::egui::pos2(drift.0, drift.1));

        // 平滑追随改成按时间算的指数衰减，帧率高低手感一致。
        // 追鼠标稍快（8/s），回到漂浮更慢（1.6/s），像被手带着走又自己荡开。
        let dt = c.ui.input(|i| i.stable_dt).clamp(0.0, 0.1);
        let rate = if over_grid.is_some() {
            1.0 - (-dt * 8.0).exp()
        } else {
            1.0 - (-dt * 1.6).exp()
        };
        let current = self.glow.unwrap_or((target.x, target.y));
        let next = (
            current.0 + (target.x - current.0) * rate,
            current.1 + (target.y - current.1) * rate,
        );
        self.glow = Some(next);

        // 先画格子，再把柔光盖上去（径向渐变从中心白到边缘全透明）。
        for week in 0..weeks {
            for day in 0..7 {
                let index = week * 7 + day;
                let Some(record) = calendar.days.get(index) else { break };
                let x = x0 + week as f32 * pitch;
                let y = y0 + day as f32 * pitch;
                c.fill(x, y, cell, cell, 1.2, level_color(record.level, dark));
            }
        }
        // 光晕裁在网格范围内，避免糊到统计行和图例上。
        let glow_card = c.clipped(x0 - 3.0, y0 - 3.0, grid_w + 6.0, grid_h + 6.0);
        // 半径放大到约 8.5 格：铺满整个网格高度，边缘还是一点点淡出去。
        // 亮度别压太狠，不然面积大了反而显得更小。
        glow_card.glow(next.0, next.1, pitch * 8.5, Color32::from_white_alpha(54));
        // 中心再叠一圈，亮度集中一点，像水面上的一点高光。
        glow_card.glow(next.0, next.1, pitch * 3.4, Color32::from_white_alpha(38));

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

        // 悬停：在指针旁边显示一行「日期 · N 次」。
        // 以前用 `on_hover_text`，那个是锚在**整个网格控件**上的，宽网格的角落
        // 会跑到左下角去，离鼠标很远。改成显式按指针位置弹。
        if grid_hovered && self.picked.is_none() {
            if let Some(pointer) = c.ui.ctx().pointer_hover_pos() {
                if let Some((week, day)) = cell_at(c.to_local(pointer)) {
                    if let Some(record) = calendar.days.get(week * 7 + day) {
                        let text = format!("{} · {} 次", record.date, record.count);
                        eframe::egui::show_tooltip_at_pointer(
                            c.ui.ctx(),
                            c.ui.layer_id(),
                            eframe::egui::Id::new("contrib-hover"),
                            |ui| {
                                ui.label(
                                    eframe::egui::RichText::new(text)
                                        .size(12.0)
                                        .color(theme::WHITE),
                                );
                            },
                        );
                    }
                }
            }
        }

        // 点击后的小卡：贴在鼠标旁边，比悬停那行多给活跃度。
        if let Some(picked) = self.picked.clone() {
            let layer = c.ui.layer_id();
            eframe::egui::show_tooltip_at(
                c.ui.ctx(),
                layer,
                eframe::egui::Id::new(("contrib-pick", &picked.date)),
                picked.at,
                |ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(
                        eframe::egui::RichText::new(&picked.date)
                            .size(13.0)
                            .strong()
                            .color(theme::WHITE),
                    );
                    let word: String = if picked.count == 1 {
                        crate::tr!("1 次贡献", "1 contribution").to_string()
                    } else {
                        crate::tr!("{count} 次贡献", "{count} contributions"; count = picked.count)
                    };
                    ui.label(
                        eframe::egui::RichText::new(word)
                            .size(12.0)
                            .color(theme::GREEN),
                    );
                    let level = crate::tr!("活跃度 {level}/4", "Level {level}/4"; level = picked.level);
                    ui.label(
                        eframe::egui::RichText::new(level)
                            .size(11.0)
                            .color(theme::SOFT_GREEN),
                    );
                },
            );
        }
        // 波光要连续动，请求下一帧。
        c.ui.ctx().request_repaint();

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
}
