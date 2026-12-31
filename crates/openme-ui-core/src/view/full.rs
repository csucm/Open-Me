use super::*;

impl Ui<'_> {
    pub(super) fn full(&mut self) {
        let s = self.s;
        let c = self.c;
        let w = self.l.width;
        let h = self.l.height;
        let (compact, side) = sidebar(w, s);
        self.l.body_x = side;
        self.panel(
            b(0., 32., side, h - 32.),
            0.,
            if s.contrast {
                c.bg
            } else if s.dark {
                0x1b202a
            } else {
                0xeff1f5
            },
            None,
        );
        self.panel(b(side - 1., 32., 1., h - 32.), 0., c.edge, None);
        if !compact {
            self.text("控制中心", b(0., 42., side, 20.), 0, c.muted, 1);
            self.text(
                self.s.connection_label(false),
                b(22., h - 68., side - 22., 20.),
                0,
                c.muted,
                0,
            );
            self.text(
                self.s.wording("Open-Revo · 模拟", "版本 0.7.7"),
                b(22., h - 44., side - 22., 20.),
                0,
                c.muted,
                0,
            );
        }
        let mut y = if compact { 42. } else { 69. };
        let menu = b(if compact { (side - 32.) / 2. } else { 18. }, y, 32., 32.);
        self.action(Action::Pane, menu);
        if s.hover == Some(Action::Pane) {
            self.panel(menu, 6., c.subtle, None)
        }
        self.text("\u{e700}", menu, 8, c.text, 1);
        y += 37.;
        for (i, (id, txt)) in [
            ("home", "状态总览"),
            ("display", "显卡与屏幕"),
            ("power", "电源与电池"),
            ("keyboard", "灯光与设备"),
            ("plugins", "插件管理"),
            ("settings", "设置与诊断"),
        ]
        .into_iter()
        .enumerate()
        {
            let pad = if compact { 7. } else { 10. };
            let r = b(pad, y, side - pad * 2. - 1., 48.);
            let a = Action::Nav(i);
            self.action(a, r);
            let cold = if i == s.page.nav() { c.tint } else { c.card };
            let hot = if i == s.page.nav() { c.tint } else { c.subtle };
            self.l.fills.push((a, self.l.cmd.len(), cold, hot));
            self.panel(r, 9., if s.hover == Some(a) { hot } else { cold }, None);
            if i == s.page.nav() {
                self.panel(b(pad, y + 15., 3., 18.), 1.5, c.accent, None)
            }
            self.icon(
                id,
                if compact { (side - 28.) / 2. } else { 20. },
                y + 10.,
                28.,
                false,
                true,
            );
            if !compact {
                self.text(txt, b(57., y, side - 66., 48.), 1, c.text, 0)
            }
            y += 53.;
        }
        let x = side + 24.;
        let width = w - x - 24.;
        if s.page != Page::Overview {
            self.details(x, width);
            return;
        }
        let order = s.draft.as_ref().unwrap_or(&s.tiles);
        let TileGrid {
            slots,
            add,
            scroll,
            max_scroll,
            end,
            cols,
            ..
        } = self.l.tile_grid(order, s.scroll[1], s.draft.is_some());
        self.l.slots = slots;
        self.l.max_scroll = max_scroll;
        self.l.scroll = scroll;
        let top = 132. - self.l.scroll;
        self.l.cmd.push(Cmd::Clip(b(side, 32., w - side, h - 32.)));
        self.icon("home", x, top - 66., 40., false, true);
        self.text(
            "状态总览",
            b(x + 50., top - 77., width - 250., 36.),
            3,
            c.text,
            0,
        );
        self.text(
            if s.declarative && s.released() {
                "当前仅监控，可在设置或托盘重新接管。"
            } else if !s.panel_note.is_empty() {
                &s.panel_note
            } else if s.shared_gpu {
                "基础面板 · 核显监控只读"
            } else if s.panel_wmi {
                "按设备实际支持的功能显示。"
            } else if s.declarative && (s.lighting.white() || s.toggle_caps[2]) {
                "基础面板 · 仅开放已确认的键盘功能"
            } else if s.declarative {
                "基础面板 · 按系统能力提供快捷控制"
            } else {
                "运行状态与常用控制，一眼掌握。"
            },
            b(x + 50., top - 34., width - 250., 20.),
            0,
            c.muted,
            0,
        );
        let right = x + width;
        if s.draft.is_some() {
            let reset = b(right - 184., top - 65., 96., 34.);
            let enabled = order != &TileOrder::default() && s.board.drag.is_none();
            if enabled {
                self.button(Action::ResetTiles, reset, false);
            } else {
                self.panel(reset, 9., c.subtle, Some(c.edge));
            }
            self.text(
                "恢复默认",
                reset,
                1,
                if enabled { c.text } else { c.muted },
                1,
            );
            self.utility(
                Action::Tiles,
                "save-layout",
                b(right - 78., top - 65., 34., 34.),
                34.,
            );
            self.utility(
                Action::Cancel,
                "cancel-layout",
                b(right - 34., top - 65., 34., 34.),
                34.,
            );
        } else {
            self.button(Action::Tiles, b(right - 110., top - 64., 110., 36.), false);
            self.icon("edit-tiles", right - 100., top - 58., 24., true, true);
            self.text(
                "编辑磁贴",
                b(right - 68., top - 64., 66., 36.),
                1,
                c.text,
                0,
            );
        }
        if let Some(id) = s.board.drag {
            self.panel(
                self.l.slots[&id],
                17.,
                if s.contrast { c.muted } else { c.subtle },
                None,
            );
        }
        if let Some(r) = add {
            let hot = s.board.drag.is_none() && s.hover == Some(Action::AddTile);
            self.panel(r, 17., if hot { c.tint } else { c.subtle }, Some(c.edge));
            let mid = r.y + r.h / 2.;
            self.text("＋", b(r.x, mid - 32., r.w, 34.), 3, c.text, 1);
            self.text("添加面板", b(r.x, mid + 5., r.w, 22.), 1, c.text, 1);
        }
        for &id in order.iter() {
            let r = s.board.position(id, self.l.slots[&id]);
            self.l.drawn.insert(id, r);
            self.l.overview_card(id, s);
            if s.board.drag != Some(id) {
                self.board_card(id, r);
            }
        }
        if let Some(r) = add.filter(|_| s.board.drag.is_none()) {
            self.action(Action::AddTile, r);
        }
        let y = top + end + 56.;
        self.text("快捷控制", b(x, y - 42., width, 30.), 4, c.text, 0);
        let unit = (width - (cols - 1) as f32 * 12.) / cols as f32;
        for j in 0..3 {
            let x = x + (j % cols) as f32 * (unit + 12.);
            let y = y + (j / cols) as f32 * 210.;
            self.panel(b(x, y, unit, 198.), 17., c.card, Some(c.edge));
            self.text(
                ["键盘与触控", "隐私与提示", "散热与唤醒"][j],
                b(x + 18., y + 14., unit - 40., 26.),
                4,
                c.text,
                0,
            );
            if j == 0 {
                self.plain_link(
                    Action::Go(Page::Devices),
                    b(x + unit - 80., y + 12., 68., 32.),
                );
                self.text("灯光", b(x + unit - 76., y + 14., 40., 26.), 0, c.text, 1);
                self.icon("utility-chevron", x + unit - 32., y + 20., 14., false, true);
            }
            for k in 0..3 {
                let i = j * 3 + k;
                let y = y + 46. + 46. * k as f32;
                let on = s.toggles[i];
                if !s.toggle_caps[i] {
                    self.icon(SYMBOLS[i], x + 17., y + 6., 34., false, false);
                    self.text(KEYS[i], b(x + 59., y + 2., unit - 73., 21.), 1, c.muted, 0);
                    self.text(
                        if i == 3 {
                            s.camera_note.unwrap_or("当前设备不可用")
                        } else {
                            "当前设备不可用"
                        },
                        b(x + 59., y + 23., unit - 73., 19.),
                        0,
                        c.muted,
                        0,
                    );
                    continue;
                }
                let a = Action::Toggle(i);
                let hot = s.hover == Some(a);
                self.icon(SYMBOLS[i], x + 17., y + 6., 34., false, on || i == 8);
                self.text(KEYS[i], b(x + 59., y + 2., unit - 120., 21.), 1, c.text, 0);
                let note = if on {
                    [
                        "Windows已开启",
                        "软件锁已开启",
                        "已切换到 F1–F12",
                        if s.declarative {
                            "Windows 设备已启用"
                        } else {
                            "相机已开启"
                        },
                        "收音已开启",
                        "已开启",
                        "强冷已开启",
                        "保持唤醒",
                        self.s.wording("模拟息屏", "仅息屏"),
                    ][i]
                } else {
                    [
                        "触摸板已关闭",
                        "软件锁已关闭",
                        "功能键模式",
                        if s.declarative {
                            "Windows 设备已禁用"
                        } else {
                            "相机已关闭"
                        },
                        "麦克风已静音",
                        "已关闭",
                        "自动温控",
                        "随系统休眠",
                        "仅息屏，电脑继续运行",
                    ][i]
                };
                let note = if unit < 242. && i == 8 && !on {
                    "仅息屏，继续运行"
                } else {
                    note
                };
                self.text(note, b(x + 59., y + 23., unit - 118., 19.), 0, c.muted, 0);
                if i == 8 {
                    let button = b(x + unit - 58., y + 11., 42., 24.);
                    self.action(a, button);
                    self.panel(
                        button,
                        8.,
                        if hot { c.tint } else { c.subtle },
                        Some(c.edge),
                    );
                    self.text("息屏", button, 0, c.text, 1)
                } else {
                    self.toggle(a, x + unit - 56., y + 11., on);
                }
            }
        }
        if let Some(id) = s.board.drag {
            let r = self.l.drawn[&id];
            self.ambient_shadow(r, 17., false);
            self.board_card(id, r);
        }
        self.l.cmd.push(Cmd::Pop);
        self.scrollbar();
    }
    fn board_card(&mut self, id: TileId, r: Box2) {
        let first = self.l.actions.len();
        let dragging = self.s.board.drag;
        let active = dragging == Some(id)
            || (dragging.is_none() && !self.s.keyboard && self.s.hover == Some(Action::Move(id)));
        self.tile(id, r, active && self.s.draft.is_some());
        if self.s.draft.is_some() {
            self.l.actions.truncate(first);
            self.action(Action::Move(id), r);
            self.panel(
                b(r.x + r.w / 2. - 17., r.y + 5., 34., 4.),
                2.,
                self.c.muted,
                None,
            );
            if dragging.is_none() {
                let a = Action::RemoveTile(id);
                let remove = b(r.x + 1., r.y + 1., 24., 24.);
                let hot = self.s.hover == Some(a);
                self.panel(
                    remove,
                    12.,
                    if hot { self.c.tint } else { self.c.card },
                    Some(self.c.edge),
                );
                self.icon(
                    "utility-minus",
                    remove.x + 5.,
                    remove.y + 5.,
                    14.,
                    false,
                    true,
                );
                self.action(a, remove);
            }
        }
    }
    fn tile(&mut self, key: TileId, r: Box2, active: bool) {
        let spec = tile_spec(key);
        let id = spec.renderer;
        let c = self.c;
        let s = self.s;
        let fill = if active && !s.contrast {
            mix(c.card, c.tint, 0.48)
        } else {
            c.card
        };
        self.panel(
            r,
            17.,
            fill,
            Some(if active && s.contrast {
                c.accent
            } else {
                c.edge
            }),
        );
        let x = r.x + 17.;
        let y = r.y + 17.;
        let w = r.w - 34.;
        let bottom = r.y + r.h - 17.;
        let title_inset = if s.draft.is_some() { 10. } else { 0. };
        if let TileId::Plugin { provider, .. } = key {
            self.text(
                spec.title,
                b(x + title_inset, y, w - title_inset, 24.),
                2,
                c.text,
                0,
            );
            self.text(provider.text(), b(x, y + 35., w, 27.), 1, c.accent, 0);
            self.text(
                self.s.wording("插件 · 只读样例", "插件 · 只读"),
                b(x, bottom - 22., w, 22.),
                0,
                c.muted,
                0,
            );
            if s.draft.is_none() {
                self.l.descriptions.push((
                    provider.key(),
                    r,
                    format!(
                        "{}，{}，{}",
                        spec.title,
                        provider.text(),
                        s.wording("插件只读样例", "只读插件")
                    ),
                ))
            }
            return;
        }
        if id < 3 {
            let integrated = s.integrated || s.shared_gpu;
            let shared = integrated && key == TileId::Vram;
            let y = r.y + 14.;
            let bottom = r.y + r.h - 15.;
            // Keep both header slots on the same row. Budget for the full
            // "3200 MHz" even before the first reading, after the edit inset.
            let header = w - title_inset;
            let (title_font, mhz_font, mhz_width) = if !shared {
                (2, 0, header - 38.)
            } else if header >= 152. {
                (2, 0, 56.)
            } else if header >= 139. {
                (5, 0, 56.)
            } else if header >= 130. {
                (5, SMALL_TEXT, 47.)
            } else {
                (COMPACT_TITLE, SMALL_TEXT, 47.)
            };
            self.text(
                tile_title(key, integrated),
                b(x + title_inset, y, header - mhz_width, 21.),
                title_font,
                c.text,
                0,
            );
            self.live_text(
                Field::Mhz(id),
                b(x + w - mhz_width, y, mhz_width, 21.),
                mhz_font,
                c.muted,
                2,
            );
            let subtitle = b(x, y + 22., w, 18.);
            if id == 2 {
                self.live_text(Field::Power(2), subtitle, MODEL_TEXT, c.muted, 0);
            } else if s.candidate {
                let fallback = match (id, integrated) {
                    (0, _) => "处理器",
                    (_, true) => "集成显卡",
                    _ if s.declarative => "显卡",
                    _ => "独立显卡",
                };
                self.live_text(Field::Model(id, fallback), subtitle, MODEL_TEXT, c.muted, 0);
            } else {
                let label = match (id, integrated) {
                    (0, _) => "模拟处理器",
                    (_, true) => "模拟集成显卡",
                    _ => "模拟独立显卡",
                };
                self.text(label, subtitle, 0, c.muted, 0);
            }
            let row = b(x, bottom - 108., w, 32.);
            if shared {
                self.shared_memory_row(row);
            } else {
                let offset = if id == 2 { 40. } else { 31. };
                self.live_text(Field::Value(id), row, 9, c.text, 0);
                self.live_text(
                    Field::Unit(id),
                    b(x + offset, row.y, w - offset, row.h),
                    1,
                    c.text,
                    0,
                );
            }
            self.live_text(
                Field::Usage(id),
                b(x, bottom - 70., 64., 20.),
                0,
                c.muted,
                0,
            );
            if id < 2 {
                self.live_text(
                    Field::Power(id),
                    b(x + 64., bottom - 70., w - 64., 20.),
                    0,
                    c.text,
                    2,
                );
            }
            // Keep the legend outside the live trace's damage rectangle.
            self.text(
                if id == 2 { "占用" } else { "功耗" },
                b(x, bottom - 47., 28., 14.),
                SMALL_TEXT,
                c.muted,
                0,
            );
            if id == 0 && s.candidate {
                self.live_text(
                    Field::CpuTopology,
                    b(x + 30., bottom - 47., w - 30., 14.),
                    SMALL_TEXT,
                    c.muted,
                    2,
                );
            }
            self.trend(Series::OVERVIEW[id], b(x, bottom - 31., w, 31.));
        } else if id == 3 {
            // A fan tile can occupy a row by itself after a reorder. Fit its
            // original 124 DIP minimum, including intermediate spring heights.
            let room = ((r.h - 124.) / 56.).clamp(0., 1.);
            let top = r.y + 10. + 4. * room;
            self.text(
                spec.title,
                b(x + title_inset, top, w - title_inset, 21.),
                2,
                c.text,
                0,
            );
            let count = s.rpm_count();
            let chart_h = 30. + 26. * room + if count == 1 { 23. + 9. * room } else { 0. };
            let chart = b(x, r.y + r.h - 12. - 3. * room - chart_h, w, chart_h);
            for (i, series) in Series::FANS.into_iter().take(count).enumerate() {
                let row = top + 23. + 3. * room + (23. + 9. * room) * i as f32;
                let height = 21. + 3. * room;
                let (ink, stroke) = series.pen(s);
                self.panel(
                    b(x, row + (height - stroke) / 2., 10., stroke),
                    stroke / 2.,
                    ink,
                    None,
                );
                self.text(s.fan_label(i), b(x + 14., row, 52., height), 0, c.muted, 0);
                self.live_text(
                    Field::Rpm(i, s.fan_label(i)),
                    b(x + 66., row, w - 66., height),
                    if w < 160. { 5 } else { 4 },
                    c.text,
                    2,
                );
            }
            if count == 0 {
                self.text("风扇数量待确认", b(x, top + 28., w, 25.), 0, c.muted, 0);
            } else {
                self.fan_trend(chart);
            }
        } else {
            self.icon(
                ["performance", "battery", "display"][id - 4],
                x,
                y,
                28.,
                false,
                true,
            );
            self.text(spec.title, b(x + 36., y, w - 36., 28.), 4, c.text, 0);
            if id == 4 {
                let meta = y + (bottom - y - 68.) / 2.;
                // A confirmed turbo variant needs four glyphs. Reserve two three-digit
                // wattages first, then give long user names the remaining space.
                let custom = s.custom_selected() || s.mode_pending;
                let available = (w - 164. - 8.).max(0.);
                let name_w = if custom {
                    available
                } else if s.confirmed_turbo().is_some() {
                    available.min(64.)
                } else {
                    available.min(48.)
                };
                let inset = if name_w >= 24. {
                    self.text(
                        s.performance_name(),
                        b(x, meta, name_w, 28.),
                        OVERVIEW_PRESET,
                        c.muted,
                        0,
                    );
                    name_w + 8.
                } else {
                    0.
                };
                let power = b(x + inset, meta, w - inset, 28.);
                if s.declarative {
                    self.text(
                        if s.released() {
                            "仅监控"
                        } else if s.panel_wmi && !s.mode_pending {
                            "原厂模式"
                        } else if s.panel_wmi {
                            "档位未确认"
                        } else {
                            "系统控制"
                        },
                        power,
                        0,
                        c.muted,
                        2,
                    );
                } else if s.mode == openme_model::MODE_UNKNOWN {
                    self.text("档位未知，暂无法切换", power, 0, c.muted, 2);
                } else if s.mode_pending {
                    self.text("请选择性能档位", power, 0, c.muted, 2);
                } else if custom {
                    // Selecting a preset does not apply its values.
                    let applied = s.details.prefs.tuning;
                    let pl1 = if s.candidate {
                        s.custom_targets
                            .pl1
                            .map_or_else(|| "—".into(), |w| w.to_string())
                    } else {
                        applied.values[0].to_string()
                    };
                    let label = if s.tuning_access().discrete {
                        let tgp = if s.candidate || applied.turbo {
                            s.custom_targets
                                .tgp
                                .map_or_else(|| "—".into(), |w| w.to_string())
                        } else {
                            applied.values[4].to_string()
                        };
                        format!("PL1: {pl1} W | TGP: {tgp} W")
                    } else {
                        format!("PL1: {pl1} W")
                    };
                    self.text(label, power, 0, c.muted, 2);
                } else {
                    self.factory_slot(power);
                }
                self.modes(x, bottom - 68., w, false)
            } else {
                if id == 5 {
                    self.panel(b(x, y + 46., 42., 15.), 3., c.card, Some(c.muted));
                    self.panel(b(x + 43., y + 50., 2., 7.), 1., c.muted, None);
                    self.l.live.push((self.l.cmd.len(), Field::Charge));
                    self.l.cmd.push(Cmd::Charge(
                        b(x + 3., y + 49., 36., 9.),
                        ChargeStyle::Overview,
                        s.readings.battery,
                    ));
                    self.live_text(
                        Field::Battery,
                        b(x + 55., y + 35., w - 55., 36.),
                        9,
                        c.text,
                        0,
                    );
                } else {
                    self.text(s.rate_text(), b(x, y + 35., w, 36.), 9, c.text, 0);
                }
                let foot = b(x, y + 72., w, 20.);
                if id == 5 {
                    self.live_text(Field::Plugged, foot, 0, c.muted, 0);
                } else {
                    self.text("当前刷新率", foot, 0, c.muted, 0);
                }
                self.panel(b(x, bottom - 63., w, 1.), 0., c.edge, None);
                for j in 0..2 {
                    let idx = (id - 5) * 2 + j;
                    let area = b(x, bottom - 56. + 28. * j as f32, w, 28.);
                    let a = [
                        Action::ChangeLimit,
                        Action::Plan,
                        Action::ChangeRate,
                        Action::LowRefresh,
                    ][idx];
                    if idx == 0 && !s.can_charge() {
                        self.text(
                            format!(
                                "限充 {} · {}",
                                s.limit_label(),
                                s.charge_reason.unwrap_or("暂不支持")
                            ),
                            area,
                            0,
                            c.muted,
                            0,
                        );
                        continue;
                    }
                    if s.declarative
                        && idx < 2
                        && (idx == 0
                            || !s.windows_panel()
                            || s.details.power.active_plan.is_empty())
                    {
                        self.text(
                            ["充电上限不可用", "电源计划不可用"][idx],
                            area,
                            0,
                            c.muted,
                            0,
                        );
                        continue;
                    }
                    if idx >= 2 && !s.rate_enabled(a) {
                        self.text(
                            if idx == 2 && s.single_rate() {
                                "仅支持此档"
                            } else if idx == 2 {
                                "刷新率不可用"
                            } else {
                                "拔电低刷不可用"
                            },
                            area,
                            0,
                            c.muted,
                            0,
                        );
                        continue;
                    }
                    self.action(a, area);
                    if s.hover == Some(a) {
                        self.panel(area, 5., c.subtle, None)
                    }
                    self.text(
                        ["充电上限", "Windows 电源计划", "调整刷新率", "拔电低刷"][idx],
                        area,
                        0,
                        c.text,
                        0,
                    );
                    if idx == 2 {
                        self.text(
                            s.rate_text(),
                            b(x + w - 90., area.y, 66., area.h),
                            0,
                            c.text,
                            2,
                        );
                    }
                    if idx <= 2 {
                        self.icon(
                            "utility-chevron",
                            x + w - 14.,
                            area.y + 7.,
                            14.,
                            false,
                            true,
                        );
                    }
                    if idx == 0 {
                        self.text(
                            s.limit_label(),
                            b(x + w - 64., area.y, 42., 28.),
                            0,
                            c.text,
                            2,
                        )
                    }
                    if idx == 3 {
                        self.text(if s.low { "已开启" } else { "已关闭" }, area, 0, c.muted, 2)
                    }
                }
            }
        }
    }
}
