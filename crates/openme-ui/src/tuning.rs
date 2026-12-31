mod ceiling;
use super::*;
use openme_protocol::{tuning_name, TuneEdit};
use TuneAction::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum EditEnd {
    Cancel,
    Enter,
    Outside,
}
impl EditEnd {
    pub(super) fn key(key: u16) -> Self {
        if key == 13 {
            Self::Enter
        } else {
            Self::Cancel
        }
    }
    pub(super) fn submits(self, tuning: bool, numeric: bool) -> bool {
        match self {
            Self::Cancel => false,
            Self::Enter => tuning || numeric,
            Self::Outside => tuning && !numeric,
        }
    }

    pub(super) fn consumes_click(s: &State, y: f32) -> bool {
        y >= 32. && Self::Outside.submits(s.page == Page::Tuning, s.details.numeric.is_some())
    }
    fn name_edit(
        self,
        s: &State,
        text: Option<&str>,
    ) -> std::result::Result<Option<TuneEdit>, &'static str> {
        let d = &s.details;
        if s.page != Page::Tuning || d.numeric.is_some() || self == Self::Cancel {
            return Ok(None);
        }
        let name = text.unwrap_or_default().trim();
        if self == Self::Outside
            && (name.is_empty()
                || (!d.naming_new && d.book.selected().is_none_or(|p| name == p.name)))
        {
            return Ok(None);
        }
        if !tuning_name(name) {
            return Err("名称需为 1–12 个 UTF-16 码元");
        }
        if !d.book.name_available(name, d.naming_new) {
            return Err("名称已被其他方案使用");
        }
        Ok(Some(if d.naming_new {
            TuneEdit::Create(
                name.to_owned(),
                d.new_tuning().ok_or("狂暴参数未确认或超出上限")?,
            )
        } else {
            TuneEdit::Rename(name.to_owned())
        }))
    }
}

fn confirm_change(s: &mut State, op: TuneAction) -> bool {
    let access = s.tuning_access();
    let d = &mut s.details;
    if matches!(op, Select(_)) {
        d.pending_tune = None;
        d.pending_import = None;
    }
    if matches!(op, Restore | Delete | Revert)
        || (matches!(op, Read) && !d.book.items.is_empty() && d.dirty(access))
    {
        d.pending_tune = Some(op);
        s.focus = Action::Tuning(Cancel);
        return true;
    }
    false
}

impl App {
    pub(super) fn cancel_inaccessible_tuning(&mut self) {
        let access = self.host.session.snapshot().tuning_access();
        let s = &mut self.state;
        if s.page != Page::Tuning {
            return;
        }
        let blocked = match s.details.numeric {
            Some(view::NumericField::Tune(4..=7)) => !access.discrete,
            Some(view::NumericField::Duty(f, _)) => f >= access.fans.count(),
            _ => false,
        };
        if blocked {
            self.editor.take();
            s.details.numeric = None;
            s.editing = false;
        }
        if !s.editing {
            s.focus = Action::Tuning(Presets);
        }
        s.details.pending_tune = None;
        s.details.pending_import = None;
    }

    pub(super) unsafe fn open_number(&mut self, field: view::NumericField) -> Result<()> {
        let s = &mut self.state;
        use view::NumericField::*;
        let d = &s.details;
        let tuning = s.page == Page::Tuning && d.book.turbo.is_some() && !d.book.items.is_empty();
        let enabled = match field {
            Brightness => s.page == Page::Display,
            Tune(i) => {
                tuning
                    && !d.fan_tab
                    && i < 8
                    && !d.gated(i)
                    && if i >= 4 {
                        s.tuning_access().discrete
                            && (!s.candidate
                                || (s.switching.status.confirmed()
                                    && d.baseline
                                        .and_then(|r| r.sample.ok()?.editor_gpu())
                                        .is_some()))
                    } else {
                        d.ceiling_edit.is_none()
                    }
            }
            Ceiling(i) => {
                tuning
                    && !d.fan_tab
                    && i < 3
                    && d.ceiling_edit.as_ref().is_some_and(|p| p.index == i)
            }
            Duty(f, _) => tuning && d.fan_tab && f < d.fans.count(),
            Response => tuning && d.fan_tab,
        };
        if !enabled || self.active != 1 {
            return Ok(());
        }
        let Some((v, range)) = field.control().range(s) else {
            return Ok(());
        };
        s.details.numeric = Some(field);
        s.editing = true;
        s.focus = Action::Field(field);
        self.render(1)?;
        let r = self.layouts[1].area(Action::Field(field));
        let arrows = matches!(field, Brightness | Tune(_) | Ceiling(_)).then_some(range);
        let text = if let Ceiling(i) = field {
            let Some(p) = self
                .state
                .details
                .ceiling_edit
                .as_ref()
                .filter(|p| p.index == i)
            else {
                return Ok(());
            };
            p.text.clone()
        } else {
            v.to_string()
        };
        match editor::Editor::number(self.active_hwnd(), arrows, &text, r, self.state.palette()) {
            Ok(ed) => self.editor = Some(ed),
            Err(_) => {
                self.state.editing = false;
                self.state.details.numeric = None;
                self.state.notice = Some("数值输入框不可用");
                self.render(1)?;
            }
        }
        Ok(())
    }
    pub(super) async unsafe fn finish_number(
        &mut self,
        field: view::NumericField,
        text: Option<String>,
    ) {
        let control = field.control();
        let number = text
            .as_deref()
            .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|s| s.parse::<i32>().ok());
        if let Some(value) =
            number.filter(|v| control.range(&self.state).is_some_and(|(_, r)| r.valid(*v)))
        {
            self.state.focus = control;
            self.set_value(value).await;
        } else {
            self.state.notice = Some(match field {
                view::NumericField::Duty(..) => "请输入 0–100 的整数",
                view::NumericField::Brightness => "亮度请输入 10–100 的整数",
                view::NumericField::Response => "请输入 100–12700 的整百毫秒值",
                view::NumericField::Tune(7) => "请按 5 MHz 步长输入范围内的整数",
                view::NumericField::Tune(_) | view::NumericField::Ceiling(_) => {
                    "请输入上下限范围内的整数"
                }
            });
        }
        self.state.focus = Action::Field(field);
    }

    pub(super) async fn manage_tune(&mut self, edit: TuneEdit) -> bool {
        // A confirmed write consumed the editor. Rebind before the next local
        // edit without replaying that write or replacing the user's draft.
        if self.state.candidate && self.state.tuning_confirmed {
            let book = self.state.details.book.clone();
            if !submit(&mut self.host, &mut self.state, Command::ReadTuningAuto).await
                || self.state.details.book != book
            {
                self.state.notice = Some("方案或设备能力已变化，请重新读取");
                return false;
            }
        }
        let d = &self.state.details;
        let mut access = self.state.tuning_access();
        if self.state.candidate
            && d.baseline
                .and_then(|r| r.sample.ok()?.editor_gpu())
                .is_none()
        {
            access.discrete = false;
        }
        let active = d.book.active.clone();
        let edit = match edit {
            TuneEdit::Select(ref id)
                if !d
                    .book
                    .items
                    .iter()
                    .any(|p| p.id == *id && self.state.tuning_access().allows(p)) =>
            {
                return false
            }
            TuneEdit::Save(_) | TuneEdit::Restore
                if d.book
                    .selected()
                    .is_none_or(|p| !self.state.tuning_access().allows(p)) =>
            {
                return false
            }
            TuneEdit::Save(t) => TuneEdit::Save(access.merge(t, d.book.saved)),
            TuneEdit::Create(name, t) => TuneEdit::Create(
                name,
                access.merge(
                    t,
                    openme_protocol::TuningAccess::creation_seed(d.prefs.tuning),
                ),
            ),
            other => other,
        };
        let ok = submit(
            &mut self.host,
            &mut self.state,
            Command::Manage { active, edit },
        )
        .await;
        self.state.details.tune_unknown = !ok;
        if ok && self.state.candidate {
            self.state.notice = Some("已保存到本地，未应用");
        }
        ok
    }

    pub(super) async fn finish_tune_name(&mut self, name: Option<String>, end: EditEnd) -> bool {
        let edit = match end.name_edit(&self.state, name.as_deref()) {
            Ok(Some(edit)) => edit,
            Ok(None) => return false,
            Err(message) => {
                self.state.notice = Some(message);
                return false;
            }
        };
        let created = self.state.details.naming_new;
        let ok = self.manage_tune(edit).await;
        if created && ok {
            self.state.details.reload();
        }
        ok
    }

    pub(super) async unsafe fn tune_action(&mut self, op: TuneAction) -> Result<()> {
        #[cfg(feature = "candidate")]
        if op == Reacquire {
            if self.active != 1 || !self.state.can_reacquire_tuning() || self.motion.is_some() {
                return Ok(());
            }
            if link::busy(&mut self.host) {
                self.state.notice = Some("正在读取设备，请稍后重试");
                return self.render(1);
            }
            let snapshot = self.host.session.snapshot();
            if snapshot.released() || !snapshot.native_modes || !snapshot.mode_unknown() {
                return self.render(1);
            }
            let cmd = Command::Hardware {
                active: true,
                expected: snapshot.revision,
            };
            if self.change_control(cmd).await {
                self.state.focus = Action::Tuning(Read);
                if self.state.tuning_read_only() {
                    self.state.notice = Some("仍无法确认硬件档位，调校保持只读");
                }
                self.tuning_read_pending = true;
                self.read_presented_tuning(false).await?;
            }
            return self.render(1);
        }
        if self.state.candidate && self.active == 1 && self.state.page == Page::Tuning && op == Read
        {
            return self.read_presented_tuning(true).await;
        }
        if self.active != 1
            || self.state.page != Page::Tuning
            || self.state.details.book.turbo.is_none()
        {
            return self.render(self.active);
        }
        let s = &mut self.state;
        let access = s.tuning_access();
        let d = &mut s.details;
        let was_empty = d.book.items.is_empty();
        let candidate = if op == Confirm {
            d.pending_tune.unwrap_or(Cancel)
        } else {
            op
        };
        if d.book.items.is_empty() && !matches!(candidate, New | RestoreDefaults | Cancel) {
            return self.render(1);
        }
        let blocked = match candidate {
            Select(i) => d.book.items.get(i).is_none_or(|p| !access.allows(p)),
            New if d.new_tuning().is_none() => return self.render(1),
            Restore => !access.allows(d.book.current()),
            _ => false,
        };
        if blocked {
            d.pending_tune = None;
            s.notice = Some("当前方案需开启独显，请切换「极致静音」或新建纯 CPU 方案");
            return self.render(1);
        }
        let confirmed = op == Confirm;
        let op = if op == Confirm {
            d.pending_tune.take().unwrap_or(Cancel)
        } else {
            if confirm_change(s, op) {
                return self.render(1);
            }
            op
        };
        let d = &mut s.details;
        match op {
            Cancel => {
                d.pending_tune = None;
                d.pending_import = None;
                s.focus = Action::Tuning(Presets);
            }
            Tab(fan) => {
                d.fan_tab = fan;
                s.scroll[1] = 0.;
                s.hover = None;
            }
            RenamePreset | New => {
                d.naming_new = op == New;
                let name = if d.naming_new {
                    String::new()
                } else {
                    d.book.current().name.clone()
                };
                s.scroll[1] = 0.;
                return self.open_name_editor(&name);
            }
            SaveLocal => {
                if s.candidate && d.can_submit() {
                    let draft = d.tuning_draft;
                    if self.manage_tune(TuneEdit::Save(draft)).await {
                        self.state.details.reload();
                    }
                }
            }
            Revert => {
                d.reload();
                s.focus = Action::Tuning(Presets);
            }
            Read => {
                if submit(&mut self.host, s, Command::ReadTuning).await {
                    s.details.reload();
                    s.details.tuning_draft = s.details.prefs.tuning;
                    s.details.tune_unknown = false;
                    s.notice = Some("已读取当前参数，方案未改动");
                } else {
                    s.details.tune_unknown = true;
                }
                s.focus = Action::Tuning(More);
            }
            Select(_) | Restore | RestoreDefaults | Delete => {
                let edit = match op {
                    Select(n) => TuneEdit::Select(d.book.items[n].id.clone()),
                    RestoreDefaults => TuneEdit::RestoreDefaults,
                    Restore => TuneEdit::Restore,
                    _ => TuneEdit::Delete,
                };
                if self.manage_tune(edit).await {
                    if op != RestoreDefaults || was_empty {
                        self.state.details.reload();
                    }
                    self.state.focus =
                        Action::Tuning(if self.state.details.book.items.is_empty() {
                            New
                        } else {
                            Presets
                        });
                }
            }
            EditLimits(i) => {
                if !d.fan_tab && d.ceiling_edit.is_none() && !d.tune_unknown {
                    let snap = self.host.session.snapshot();
                    if let Some(pop) =
                        view::CeilingPopover::new(i, snap.profile, snap.revision.0, &d.book)
                    {
                        let l = &self.layouts[1];
                        let r = l.area(Action::Tuning(op));
                        let shift = if r.y < 40. {
                            r.y - 40.
                        } else {
                            (r.y + r.h - l.height + l.footer + 8.).max(0.)
                        };
                        s.scroll[1] = (l.scroll + shift).clamp(0., l.max_scroll);
                        d.ceiling_edit = Some(pop);
                        s.focus = Action::Knob(Knob::Ceiling(i));
                        s.menu = None;
                        s.hover = None;
                        s.notice = None;
                    }
                } else if d.tune_unknown {
                    s.notice = Some("请先重读调校状态");
                }
            }
            DefaultLimit | CancelLimits | AcceptLimits => (),
            Import if confirmed => {
                if let Some((name, tuning)) = d.pending_import.take() {
                    if self.manage_tune(TuneEdit::Create(name, tuning)).await {
                        self.state.details.reload();
                        self.state.notice = Some("已导入为新方案 · 未应用");
                        self.state.focus = Action::Tuning(Presets);
                    }
                }
            }
            Import | Export => {
                use openme_protocol::{PresetFile, TUNE_LIMIT};
                use openme_ui::files::*;
                let mut dlg = dialog::Native(self.windows.0[1]);
                if op == Import {
                    if !d.book.can_create() {
                        s.notice = Some("方案库已满，请先删除一个自建方案");
                        return self.render(1);
                    }
                    let book = &d.book;
                    match selected(&mut dlg, Kind::Import, |path| async move {
                        PresetFile::import(&dialog::read(&path, TUNE_LIMIT)?, book)
                    })
                    .await
                    {
                        Ok(Some(file)) => {
                            let name = if book.name_available(&file.name, true) {
                                Some(file.name)
                            } else {
                                (1..=book.items.len() + 1)
                                    .map(|i| format!("导入方案 {i}"))
                                    .find(|n| book.name_available(n, true))
                            };
                            if let Some(name) = name {
                                d.pending_import = Some((name, file.tuning));
                                d.pending_tune = Some(Import);
                                s.focus = Action::Tuning(Cancel)
                            } else {
                                s.notice = Some("方案库已满或名称不可用")
                            }
                        }
                        Ok(None) => (),
                        Err(_) => s.notice = Some("导入失败，请检查方案格式、名称与功耗范围"),
                    }
                } else {
                    let book = &d.book;
                    let draft = d.tuning_draft;
                    match selected(&mut dlg, Kind::Export, |path| async move {
                        let bytes =
                            PresetFile::export(book, draft).map_err(|_| "当前草稿超出允许范围")?;
                        dialog::save(&path, &bytes)
                    })
                    .await
                    {
                        Ok(Some(())) => s.notice = Some("已导出当前调校草稿"),
                        Ok(None) => (),
                        Err(reason) => s.notice = Some(reason),
                    }
                }
            }
            More | Presets | Confirm | Reacquire => (),
        }
        self.render(1)
    }
}

#[cfg(test)]
mod naming_tests {
    use super::*;
    use EditEnd::{Enter, Outside};

    fn tuning() -> State {
        let mut s = State::default();
        s.page = Page::Tuning;
        s
    }

    #[test]
    fn selection_discards_dirty_state_and_new_ignores_invalid_draft() {
        let mut s = tuning();
        s.details.tuning_draft.values[0] = 999;
        s.details.naming_new = true;
        assert!(!s.details.can_submit());
        assert_eq!(
            Enter.name_edit(&s, Some("新方案")),
            Ok(Some(TuneEdit::Create(
                "新方案".into(),
                openme_protocol::Tuning::preset(2)
            )))
        );
        for op in [Delete, Restore, Revert, Read] {
            assert!(confirm_change(&mut s, op));
        }
        s.details.pending_import = Some(("未导入".into(), s.details.tuning_draft));
        let i = s
            .details
            .book
            .items
            .iter()
            .position(|p| p.id == "preset_quiet")
            .unwrap();
        assert!(!confirm_change(&mut s, Select(i)));
        assert!(s.details.pending_tune.is_none() && s.details.pending_import.is_none());
        s.details.book.active = s.details.book.items[i].id.clone();
        assert!(s.details.book.restore());
        s.details.reload();
        assert_eq!(s.details.tuning_draft, s.details.book.saved);
        assert_eq!(
            Enter.name_edit(&s, Some("新方案")),
            Ok(Some(TuneEdit::Create(
                "新方案".into(),
                openme_protocol::Tuning::preset(2)
            )))
        );
    }
    #[test]
    fn outside_creates_from_empty_or_renames_without_applying() {
        let mut s = tuning();
        assert_eq!(
            Outside.name_edit(&s, Some("  轻负载  ")),
            Ok(Some(TuneEdit::Rename("轻负载".into())))
        );
        while !s.details.book.items.is_empty() {
            s.details.book.remove_selected();
        }
        s.details.naming_new = true;
        let expected = TuneEdit::Create("第一套".into(), openme_protocol::Tuning::preset(2));
        for end in [Outside, Enter] {
            assert_eq!(
                end.name_edit(&s, Some(" 第一套 ")),
                Ok(Some(expected.clone()))
            );
        }
    }
    #[test]
    fn outside_silently_skips_empty_composing_and_unchanged_names() {
        let mut s = tuning();
        let name = format!(" {} ", s.details.book.current().name);
        assert_eq!(Outside.name_edit(&s, Some(&name)), Ok(None));
        for create in [false, true] {
            s.details.naming_new = create;
            for text in [None, Some(""), Some(" 　")] {
                assert_eq!(Outside.name_edit(&s, text), Ok(None));
            }
            assert_eq!(
                Enter.name_edit(&s, Some("  ")),
                Err("名称需为 1–12 个 UTF-16 码元")
            );
        }
    }
    #[test]
    fn outside_reports_duplicates_and_utf16_overflow_without_edit() {
        let mut s = tuning();
        let book = s.details.book.clone();
        let taken = &book
            .items
            .iter()
            .find(|p| p.id != book.active)
            .unwrap()
            .name;
        for create in [false, true] {
            s.details.naming_new = create;
            assert_eq!(
                Outside.name_edit(&s, Some(taken)),
                Err("名称已被其他方案使用")
            );
            assert_eq!(
                Outside.name_edit(&s, Some("12345678901😀")),
                Err("名称需为 1–12 个 UTF-16 码元")
            );
            assert!(Outside
                .name_edit(&s, Some("1234567890😀"))
                .unwrap()
                .is_some());
            assert_eq!(s.details.book, book);
        }
    }
    #[test]
    fn body_click_is_consumed_but_caption_and_numeric_clicks_continue() {
        let mut s = tuning();
        assert!(!EditEnd::consumes_click(&s, 31.9));
        assert!(EditEnd::consumes_click(&s, 32.));
        s.details.naming_new = true;
        assert!(EditEnd::consumes_click(&s, 420.));
        s.details.numeric = Some(view::NumericField::Tune(0));
        assert!(!EditEnd::consumes_click(&s, 420.));
        assert_eq!(Outside.name_edit(&s, Some("123")), Ok(None));
    }
    #[test]
    fn escape_tab_and_lifecycle_cancel_and_numeric_requires_enter() {
        let mut s = tuning();
        for key in [27, 9, 117, 119] {
            assert_eq!(EditEnd::key(key).name_edit(&s, Some("不可提交")), Ok(None));
        }
        for tuning in [true, false] {
            assert!(!Outside.submits(tuning, true));
            assert!(EditEnd::key(13).submits(tuning, true));
            assert!(!EditEnd::Cancel.submits(tuning, true));
        }
        s.page = Page::Display;
        assert_eq!(Outside.name_edit(&s, Some("不可提交")), Ok(None));
    }
}
