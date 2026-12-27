use super::*;

#[derive(Clone, Copy, PartialEq)]
pub enum CommunityImage {
    WeChat,
    Alipay,
    Group,
}

impl CommunityImage {
    fn image(self) -> (&'static str, f32, &'static str) {
        match self {
            Self::WeChat => ("sponsor-wechat", 1267. / 1723., "微信赞助码"),
            Self::Alipay => ("sponsor-alipay", 1188. / 1782., "支付宝赞助码"),
            Self::Group => ("group", 1., "交流群二维码"),
        }
    }
}

/// The original confirmation stays bound to the revision and ticket that
/// were visible when the user opened this dialog.
pub struct DataDialog {
    pub title: &'static str,
    pub rows: Vec<(&'static str, String)>,
    pub picture: Option<CommunityImage>,
    pub return_to: ServiceAction,
    pub confirm: Option<(DataAction, u64, u64)>,
    pub exit: bool,
}

impl DataDialog {
    pub fn community(op: ServiceAction) -> Option<Self> {
        let (title, image) = match op {
            Sponsor => ("赞助支持", CommunityImage::WeChat),
            ChatGroup => ("交流群", CommunityImage::Group),
            _ => return None,
        };
        Some(Self {
            title,
            rows: Vec::new(),
            picture: Some(image),
            return_to: op,
            confirm: None,
            exit: false,
        })
    }

    pub fn select_sponsor(&mut self, op: ServiceAction) -> bool {
        if self.return_to != Sponsor {
            return false;
        }
        self.picture = Some(match op {
            WeChat => CommunityImage::WeChat,
            Alipay => CommunityImage::Alipay,
            _ => return false,
        });
        true
    }

    pub fn description(&self) -> String {
        if let Some(picture) = self.picture {
            return picture.image().2.into();
        }
        let mut text = self.title.to_owned();
        for (label, value) in &self.rows {
            text.push(' ');
            text.push_str(label);
            text.push(' ');
            text.push_str(value);
        }
        text
    }
}

// Two bounded lines in the DirectWrite character-trimming format. Preserve
// the leaf on exceptional lengths. UI Automation gets the entire path.
pub(super) fn lines(value: &str) -> (String, String) {
    // The normal portable path plus the backup filename is 113 ASCII
    // characters. Prefer a directory boundary, leaving both lines bounded.
    let cap = if value.is_ascii() { 60 } else { 46 };
    let count = value.chars().count();
    if count <= cap {
        return (value.to_owned(), String::new());
    }
    if count > cap * 2 {
        let first = value.chars().take(cap).collect();
        let last = value.chars().skip(count - cap + 1).collect::<String>();
        return (first, format!("…{last}"));
    }
    let split = value
        .chars()
        .take(cap)
        .enumerate()
        .filter(|(i, c)| *c == '\\' && count - (i + 1) <= cap)
        .map(|(i, _)| i + 1)
        .last()
        .unwrap_or(cap);
    (
        value.chars().take(split).collect(),
        value.chars().skip(split).collect(),
    )
}

#[test]
fn q67_path_ellipsis_preserves_leaf_and_accessible_text() {
    let path = format!("D:\\{}\\config-backups", "数据📁".repeat(90));
    let (first, last) = lines(&path);
    assert!(first.starts_with("D:\\") && last.ends_with("config-backups"));
    assert!(first.chars().count() <= 46 && last.chars().count() <= 46);
    let dialog = DataDialog {
        title: "目录",
        rows: vec![("目录位置", path.clone())],
        picture: None,
        return_to: ReloadStorage,
        confirm: None,
        exit: false,
    };
    assert!(dialog.description().contains(&path));
}

#[test]
fn q67_exit_prompt_only_allows_dismissal() {
    let mut s = State {
        candidate: true,
        page: Page::Storage,
        ..State::default()
    };
    s.details.data_dialog = Some(DataDialog {
        title: "配置已更新",
        rows: vec![("退出", "关闭后退出".into())],
        picture: None,
        return_to: ReloadStorage,
        confirm: None,
        exit: true,
    });
    let l = Layout::new(true, 920., 600., &s);
    assert_eq!(l.actions.len(), 1);
    assert_eq!(l.actions[0].0, A(DialogClose));
    assert_eq!(DialogClose.label(&s), "退出");
}

impl Ui<'_> {
    pub(crate) fn data_modal(&mut self, w: f32, h: f32) {
        let Some(d) = self.s.details.data_dialog.as_ref() else {
            return;
        };
        self.l.actions.clear();
        self.l.descriptions.clear();
        self.l.footer = 0.;
        self.l.max_scroll = 0.;
        let (width, height) = match d.picture {
            Some(_) => (
                448f32.min(w - 36.),
                (if d.return_to == Sponsor {
                    600f32
                } else {
                    556f32
                })
                .min(h - 48.),
            ),
            None => (
                684f32.min(w - 36.),
                (132. + 84. * d.rows.len() as f32).min(h - 48.),
            ),
        };
        let (x, y) = ((w - width) / 2., (h - height) / 2.);
        let card = b(x, y, width, height);
        let c = self.s.palette_for(3);
        if !self.s.contrast {
            self.l
                .cmd
                .push(Cmd::Translucent(b(0., 0., w, h), 0., 0x101620, 0.38));
            self.ambient_shadow(card, 14., false);
        }
        self.panel(
            card,
            14.,
            c.card,
            Some(if self.s.contrast { c.text } else { c.edge }),
        );
        self.text(d.title, b(x + 24., y + 14., width - 48., 32.), 4, c.text, 0);
        if let Some(picture) = d.picture {
            let mut top = y + 52.;
            if d.return_to == Sponsor {
                for (i, (op, label)) in [(WeChat, "微信"), (Alipay, "支付宝")]
                    .into_iter()
                    .enumerate()
                {
                    let tab = b(w / 2. - 104. + i as f32 * 108., top, 100., 32.);
                    self.pill(A(op), tab, label, op.on(&self.s.details) == Some(true));
                }
                top += 44.;
            }
            let (key, aspect, _) = picture.image();
            let span = y + height - 84. - top;
            let ph = span.min((width - 48.) / aspect).max(0.);
            let pw = ph * aspect;
            let rect = b((w - pw) / 2., top + (span - ph) / 2., pw, ph);
            self.l.cmd.push(Cmd::Icon(rect, key.into()));
        }
        let step = (height - 132.) / d.rows.len().max(1) as f32;
        for (i, (label, value)) in d.rows.iter().enumerate() {
            let top = y + 52. + i as f32 * step;
            let left = x + 24.;
            let span = width - 48.;
            self.text(*label, b(left, top, span, 23.), 2, c.text, 0);
            let (first, second) = lines(value);
            for (j, line) in [first, second].into_iter().enumerate() {
                if !line.is_empty() {
                    self.text(
                        line,
                        b(left, top + 25. + j as f32 * 21., span, 21.),
                        crate::view::MODEL_TEXT,
                        c.muted,
                        0,
                    );
                }
            }
        }
        let right = x + width - 24.;
        let bottom = y + height;
        self.rule(x + 24., bottom - 72., width - 48.);
        if d.return_to == StoragePath {
            use openme_model::service::OpenTarget::*;
            for (index, (target, label)) in [
                (DataRoot, "打开数据目录"),
                (ConfigDir, "打开配置目录"),
                (BackupDir, "打开备份目录"),
            ]
            .into_iter()
            .enumerate()
            {
                self.pill(
                    A(OpenFolder(target)),
                    b(x + 24. + index as f32 * 142., bottom - 54., 132., 36.),
                    label,
                    false,
                );
            }
        }
        if d.confirm.is_some() {
            self.pill(
                A(DialogAccept),
                b(right - 208., bottom - 54., 98., 36.),
                "确认",
                false,
            );
        }
        let close = if d.confirm.is_some() {
            "取消"
        } else if d.exit {
            "退出"
        } else {
            "关闭"
        };
        self.pill(
            A(DialogClose),
            b(right - 98., bottom - 54., 98., 36.),
            close,
            false,
        );
        if self.s.keyboard {
            let r = self.l.area(self.s.focus);
            if r.w > 0. {
                self.l.cmd.push(Cmd::Stroke(
                    r.inset(-2.),
                    8.,
                    if self.s.contrast { c.text } else { c.accent },
                    1.,
                    2.,
                ));
            }
        }
    }
}
