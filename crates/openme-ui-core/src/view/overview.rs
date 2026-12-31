use super::{b, BTreeMap, Box2, Layout, TileId, TileOrder};
use openme_model::mini::Demand;
use taffy::prelude::*;

pub(crate) struct TileSpec {
    pub title: &'static str,
    pub span: u16,
    height: f32,
    pub renderer: usize,
    pub fields: u16,
}
pub fn tile_title(id: TileId, integrated: bool) -> &'static str {
    if integrated && id == TileId::Vram {
        "共享 GPU 内存"
    } else {
        tile_spec(id).title
    }
}
pub(crate) fn tile_spec(id: TileId) -> TileSpec {
    use TileId::*;
    let (title, span, height, renderer, fields) = match id {
        Cpu => ("CPU", 1, 180., 0, Demand::CPU_TEMP | Demand::CPU_METRICS),
        Gpu => ("GPU", 1, 180., 1, Demand::GPU_TEMP | Demand::GPU_METRICS),
        Vram => ("显存", 1, 180., 2, Demand::VRAM),
        Fan => ("散热", 1, 124., 3, Demand::CPU_FAN | Demand::SECOND_FAN),
        Performance => ("性能模式", 2, 180., 4, 0),
        Battery => ("电源与电池", 1, 199., 5, Demand::BATTERY),
        Display => ("屏幕", 1, 199., 6, 0),
        Plugin { provider, .. } => (provider.name(), 1, 128., 7, 0),
    };
    TileSpec {
        title,
        span,
        height,
        renderer,
        fields,
    }
}
#[derive(Default)]
pub(crate) struct TileGrid {
    pub slots: BTreeMap<TileId, Box2>,
    pub cells: BTreeMap<TileId, usize>,
    pub add: Option<Box2>,
    pub scroll: f32,
    pub max_scroll: f32,
    pub end: f32,
    pub cols: usize,
    pub x: f32,
    pub pitch: f32,
}
impl Layout {
    pub(crate) fn tile_grid(&self, order: &TileOrder, scroll: f32, editing: bool) -> TileGrid {
        let x = self.body_x + 24.;
        let width = self.width - x - 24.;
        let (rects, end) = board(
            width,
            order,
            editing && order.missing(self.plugin_prefs).next().is_some(),
        );
        let max_scroll = (132. + end + 56. + 198. + 26. - self.height).max(0.);
        let scroll = scroll.min(max_scroll);
        let pitch = (width + 12.) / 4.;
        let mut grid = TileGrid {
            x,
            pitch,
            scroll,
            max_scroll,
            end,
            cols: 3,
            ..Default::default()
        };
        let mut row = 0;
        let mut y = 0.;
        for &(id, r) in rects.iter() {
            if r.y > y + 0.5 {
                row += 1;
                y = r.y;
            }
            let pos = r.shift(x, 132. - scroll);
            if let Some(key) = id {
                grid.cells
                    .insert(key, row * 4 + (r.x / pitch).round() as usize);
                grid.slots.insert(key, pos);
            } else {
                grid.add = Some(pos);
            }
        }
        grid
    }
}
type Geometry = (std::rc::Rc<[(Option<TileId>, Box2)]>, f32);
struct BoardEntry {
    width: f32,
    order: TileOrder,
    add: bool,
    geometry: Geometry,
}
// Cache only logical, origin-relative Taffy output. DPI, viewport clipping,
// translations and the current scroll limit are applied by the caller.
thread_local! {
    static BOARDS:std::cell::RefCell<Vec<BoardEntry>>=const {std::cell::RefCell::new(Vec::new())};
}
fn board(width: f32, order: &TileOrder, add: bool) -> Geometry {
    BOARDS.with(|entries| {
        let mut entries = entries.borrow_mut();
        if let Some(i) = entries
            .iter()
            .position(|e| e.width == width && e.add == add && e.order == *order)
        {
            let hit = entries.remove(i);
            let result = hit.geometry.clone();
            entries.push(hit);
            return result;
        }
        let geometry = compute_board(width, order, add);
        if entries.len() == 16 {
            entries.remove(0);
        }
        entries.push(BoardEntry {
            width,
            order: order.clone(),
            add,
            geometry: geometry.clone(),
        });
        geometry
    })
}
fn compute_board(width: f32, order: &TileOrder, add: bool) -> Geometry {
    if order.is_empty() && !add {
        return (Default::default(), 0.);
    }
    super::telemetry::count_grid();
    let mut tree = TaffyTree::<()>::new();
    tree.disable_rounding();
    let keys = order
        .iter()
        .copied()
        .map(Some)
        .chain(add.then_some(None))
        .collect::<Vec<_>>();
    let children = keys
        .iter()
        .map(|id| {
            let (columns, height) = id
                .map(|key| {
                    let spec = tile_spec(key);
                    (spec.span, spec.height)
                })
                .unwrap_or((1, 112.));
            tree.new_leaf(Style {
                grid_column: span(columns),
                min_size: Size {
                    width: length(0_f32),
                    height: length(height),
                },
                ..Default::default()
            })
            .unwrap()
        })
        .collect::<Vec<_>>();
    let parent = tree
        .new_with_children(
            Style {
                display: Display::Grid,
                grid_template_columns: vec![fr(1_f32); 4],
                gap: Size {
                    width: length(12_f32),
                    height: length(12_f32),
                },
                size: Size {
                    width: length(width),
                    height: auto(),
                },
                ..Default::default()
            },
            &children,
        )
        .unwrap();
    tree.compute_layout(
        parent,
        Size {
            width: AvailableSpace::Definite(width),
            height: AvailableSpace::MaxContent,
        },
    )
    .unwrap();
    let end = tree.layout(parent).unwrap().size.height;
    (
        keys.into_iter()
            .zip(children)
            .map(|(id, node)| {
                let v = tree.layout(node).unwrap();
                (
                    id,
                    b(v.location.x, v.location.y, v.size.width, v.size.height),
                )
            })
            .collect(),
        end,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::{Action, Cmd, State, OVERVIEW_PRESET};

    #[test]
    fn authorized_cards_share_grid_scroll_drag_and_keyboard_undo_without_sampling() {
        use crate::controls::TileStep;
        use openme_model::plugins::{PluginEdit::*, PluginId::*};
        let mut s = State::default();
        s.compact = Some(false);
        let base = narrow(&s);
        let mut order = s.tiles.clone();
        for (i, id) in [Mint, Iris, Notes].into_iter().enumerate() {
            for op in [Enable(id, true), Grant(id, true)] {
                s.details.plugins.edit(op, &mut order).unwrap()
            }
            assert_eq!(
                order.missing(s.details.plugins.prefs).collect::<Vec<_>>(),
                [id.tile()]
            );
            order = order.add(id.tile()).unwrap();
            assert!(order.add(id.tile()).is_none());
            s.tiles = order.clone();
            let l = narrow(&s);
            assert_eq!(l.slots.len(), 8 + i);
            assert!(l.max_scroll > base.max_scroll);
            assert_eq!(l.demand.0, base.demand.0);
            let g = l.tile_grid(&order, 0., false);
            assert_eq!(g.cells[&id.tile()], 8 + i);
            assert_eq!(g.cells[&TileId::Performance], 4);
            assert!(g.slots[&TileId::Performance].w > 2. * g.slots[&id.tile()].w);
        }
        s.draft = Some(order.clone());
        let l = Layout::new(true, 1180., 850., &s);
        assert!(l.area(Action::AddTile).w == 0.);
        let id = Mint.tile();
        let old = order.clone();
        s.board.reorder(&l, &mut order, id, TileStep::Right, false);
        assert_ne!(old, order);
        s.board.undo(&mut order);
        assert_eq!(old, order);
        let a = l.drawn[&id];
        let b = l.drawn[&Iris.tile()];
        s.board
            .begin(id, a.x + a.w / 2., a.y + a.h / 2., &l, &order);
        s.board.sample(b.x + b.w / 2., b.y + b.h / 2.);
        s.board.drop_at(&l, &mut order, false);
        assert_ne!(old, order);
        s.board.undo(&mut order);
        assert_eq!(order, old);
        s.board.change(&mut order, TileOrder::default());
        assert_eq!(order.len(), 7);
        s.draft = Some(order.clone());
        assert!(narrow(&s).area(Action::AddTile).w > 0.);
        s.draft = None;
        s.tiles = vec![id, Iris.tile(), Notes.tile()].try_into().unwrap();
        assert_eq!(narrow(&s).demand.0, 0);
    }
    fn narrow(s: &State) -> Layout {
        let layout = Layout::at_dpi(true, 920., 600., s, 144);
        assert_eq!(layout.body_x, 156.);
        assert!(!layout.actions.iter().any(|(a, _)| *a == Action::Rename));
        layout
    }

    fn text_box(l: &Layout, label: &str, style: usize, alignment: i8) -> Box2 {
        l.cmd
            .iter()
            .find_map(|cmd| match cmd {
                Cmd::Text(r, t, f, _, a) if t == label && *f == style && *a == alignment => {
                    Some(*r)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing text: {label}"))
    }

    #[test]
    fn selected_name_is_read_only_and_leaves_room_for_applied_power() {
        let mut s = State::default();
        s.compact = Some(false);
        s.tiles = TileOrder::try_from(vec![TileId::Performance]).unwrap();
        s.mode = 3;
        let name = "自定义长名称验证方案甲乙";
        assert!(s.details.book.create(name, openme_model::Tuning::preset(0)));
        s.selection.applied = Some(s.details.book.current().clone());
        s.custom_targets.tgp = Some(115);
        s.details.prefs.tuning = openme_model::Tuning::preset(2);
        let l = narrow(&s);
        let left = text_box(&l, name, OVERVIEW_PRESET, 0);
        assert!(!l.demand.has(Demand::FACTORY));
        let right = text_box(&l, "PL1: 70 W | TGP: 115 W", 0, 2);
        assert!(left.w >= 24. && left.x + left.w + 8. <= right.x);
        assert!(right.w >= 164. && right.y == left.y);
        assert!(right.x + right.w <= l.width && left.y + left.h < l.height);
        assert_eq!(l.hit(left.x + 4., left.y + 10.), None);
    }

    #[test]
    fn q60_unknown_full_never_offers_a_guessed_mode() {
        let mut s = State::default();
        s.candidate = true;
        s.compact = Some(false);
        s.tiles = vec![TileId::Performance].try_into().unwrap();
        s.mode = openme_model::MODE_UNKNOWN;
        s.mode_pending = true;
        assert_eq!(s.performance_name(), "档位未知");
        text_box(&narrow(&s), "档位未知，暂无法切换", 0, 2);
        assert!(s.candidate_block_reason().unwrap().contains("档位未知"));
    }
    #[test]
    fn q49_mixed_flags_show_no_applied_preset_or_power() {
        let mut s = State::default();
        s.candidate = true;
        s.compact = Some(false);
        s.tiles = vec![TileId::Performance].try_into().unwrap();
        s.mode = 3;
        s.mode_pending = true;
        assert_eq!(s.performance_name(), "档位待确认");
        text_box(&narrow(&s), "请选择性能档位", 0, 2);
        assert!(!s.saved_tuning_is_applied());
    }
    #[test]
    fn startup_custom_never_displays_preference_defaults_as_observations() {
        let mut s = State::default();
        s.candidate = true;
        s.compact = Some(false);
        s.tiles = vec![TileId::Performance].try_into().unwrap();
        s.mode = 3;
        assert_eq!(s.details.prefs.tuning.values[0], 45);
        assert_eq!(s.performance_name(), "自定义");
        text_box(&narrow(&s), "PL1: — W | TGP: — W", 0, 2);
        s.custom_targets.pl1 = Some(75);
        text_box(&narrow(&s), "PL1: 75 W | TGP: — W", 0, 2);
        s.custom_targets.tgp = Some(140);
        s.custom_targets.matched_name = Some("均衡电竞".into());
        assert_eq!(s.performance_name(), "均衡电竞");
        text_box(&narrow(&s), "PL1: 75 W | TGP: 140 W", 0, 2);
        assert!(s.selection.applied.is_none() && !s.tuning_confirmed);
    }

    #[test]
    fn custom_tgp_uses_confirmed_total_or_dash_without_polling() {
        let mut s = State::default();
        s.compact = Some(false);
        s.tiles = vec![TileId::Performance].try_into().unwrap();
        s.candidate = true;
        s.mode = 3;
        let t = &mut s.details.prefs.tuning;
        t.values[0] = 75;
        s.custom_targets.pl1 = Some(75);
        t.values[4] = 115;
        t.values[5] = 15;
        t.boost = true;
        t.turbo = false;
        for (target, label) in [(Some(130), "130"), (None, "—")] {
            s.custom_targets.tgp = target;
            let layout = narrow(&s);
            text_box(&layout, &format!("PL1: 75 W | TGP: {label} W"), 0, 2);
            assert_eq!(layout.demand.0, 0);
        }
        s.details.prefs.tuning.turbo = true;
        s.details.prefs.tuning.boost = false;
        s.custom_targets.tgp = Some(140);
        text_box(&narrow(&s), "PL1: 75 W | TGP: 140 W", 0, 2);
        s.details.prefs.running_gpu = 0;
        text_box(&narrow(&s), "PL1: 75 W", 0, 2);
    }

    #[test]
    fn sleeping_custom_mode_omits_tgp_only_when_discrete_is_off() {
        let mut s = State::default();
        s.compact = Some(false);
        s.tiles = vec![TileId::Performance].try_into().unwrap();
        s.mode = 3;
        s.custom_targets.tgp = Some(115);
        s.details.prefs.tuning = openme_model::Tuning::preset(2);
        s.details.prefs.running_gpu = 0;
        let l = narrow(&s);
        text_box(&l, "PL1: 70 W", 0, 2);
        assert!(!l
            .cmd
            .iter()
            .any(|c| matches!(c,Cmd::Text(_,v,..) if v.contains("TGP"))));
        assert_eq!(l.demand.0, 0);
        s.gpu = 0;
        s.details.prefs.running_gpu = 1;
        text_box(&narrow(&s), "PL1: 70 W | TGP: 115 W", 0, 2);
    }

    #[test]
    fn q56_pending_factory_mode_hides_old_label_and_power_in_both_panels() {
        let mut s = State::default();
        s.candidate = true;
        s.mode_pending = true;
        s.compact = Some(false);
        s.tiles = TileOrder::try_from(vec![TileId::Performance]).unwrap();
        for mode in 0..=2 {
            s.mode = mode;
            let full = narrow(&s);
            assert!(!full.demand.has(Demand::FACTORY));
            assert!(full
                .cmd
                .iter()
                .any(|c| matches!(c, Cmd::Text(_, t, ..) if t == "请选择性能档位")));
            let mini = Layout::new(false, 360., 760., &s);
            assert!(mini
                .cmd
                .iter()
                .any(|c| matches!(c, Cmd::Text(_, t, ..) if t == "性能模式：档位待确认")));
        }
    }

    #[test]
    fn factory_modes_keep_their_read_only_labels_and_power_targets() {
        let mut s = State::default();
        s.compact = Some(false);
        s.tiles = TileOrder::try_from(vec![TileId::Performance]).unwrap();
        for (mode, available) in [(0, true), (1, true), (2, true), (3, false)] {
            s.mode = mode;
            s.custom = available;
            s.named_mode = mode;
            let l = narrow(&s);
            assert_eq!(l.demand.has(Demand::FACTORY), mode < 3);
            let tile = l.drawn[&TileId::Performance];
            let label = ["办公", "均衡", "狂暴", "自定义"][mode];
            let left = text_box(&l, label, OVERVIEW_PRESET, 0);
            let right = text_box(&l, "原厂目标 PL1: — W | TGP: — W", 0, 2);
            assert!(left.x + left.w + 8. <= right.x && right.w >= 200.);
            assert_eq!(right.x + right.w, tile.x + tile.w - 17.);
            assert_eq!(l.hit(left.x + 4., left.y + 10.), None);
            assert!(!l.cmd.iter().any(|cmd| matches!(cmd, Cmd::Text(_, t, ..)
                if t == &s.name || t == &s.details.book.current().name)));
        }
    }

    #[test]
    fn r33_factory_visibility_follows_live_topology_without_relayout() {
        use openme_model::GpuStatus::*;
        for width in [760., 920.] {
            let mut s = State::default();
            s.candidate = true;
            s.compact = Some(false);
            s.tiles = vec![TileId::Performance].try_into().unwrap();
            s.mode = 2;
            s.switching.status = Unconfirmed;
            s.details.prefs.running_gpu = 1;
            s.readings.factory.pl1 = Some(145);
            let mut l = Layout::new(true, width, 600., &s);
            let counts = crate::view::layout_counts();
            let cpu = "原厂目标 PL1: 145 W";
            let slot = text_box(&l, cpu, 0, 2);
            let prefix = if width == 760. { "" } else { "原厂目标 " };
            let pending = format!("{prefix}PL1: 145 W | TGP: — W");
            let gpu = format!("{prefix}PL1: 145 W | TGP: 115 W");
            for (status, running, integrated, tgp, expected) in [
                (Ready, 1, false, None, pending.as_str()),
                (Ready, 1, false, Some(115), gpu.as_str()),
                (PanelOnly, 1, false, Some(115), cpu),
                (RunningOnly, 2, false, Some(115), gpu.as_str()),
                (Ready, 0, false, Some(115), cpu),
                (Balanced, 1, false, Some(115), gpu.as_str()),
                (Ready, 0, true, Some(115), cpu),
                (Ready, 1, false, None, pending.as_str()),
                (Unconfirmed, 1, false, None, cpu),
            ] {
                s.switching.status = status;
                s.details.prefs.running_gpu = running;
                s.integrated = integrated;
                s.readings.factory.tgp = tgp;
                assert_eq!(l.refresh_live(&s).0.len(), 1);
                let r = text_box(&l, expected, 0, 2);
                assert_eq!((r.x, r.y, r.w, r.h), (slot.x, slot.y, slot.w, slot.h));
                assert!(l.refresh_live(&s).0.is_empty());
            }
            assert_eq!(crate::view::layout_counts(), counts);
        }
    }

    #[test]
    fn factory_slot_follows_running_gpu_in_all_three_modes() {
        let mut s = State::default();
        s.compact = Some(false);
        s.tiles = vec![TileId::Performance].try_into().unwrap();
        for mode in 0..3 {
            s.mode = mode;
            for width in [760., 920.] {
                s.gpu = 1;
                s.details.prefs.running_gpu = 0;
                s.readings.factory = Default::default();
                let mut l = Layout::new(true, width, 600., &s);
                assert_eq!(l.demand.0, Demand::FACTORY);
                text_box(&l, "原厂目标 PL1: — W", 0, 2);
                let before = crate::view::layout_counts();
                s.readings.factory.pl1 = Some(65);
                assert_eq!(l.refresh_live(&s).0.len(), 1);
                text_box(&l, "原厂目标 PL1: 65 W", 0, 2);
                // A late GPU value cannot reintroduce TGP or dirty a PL1-only slot.
                s.readings.factory.tgp = Some(105);
                assert!(l.refresh_live(&s).0.is_empty());
                assert_eq!(before, crate::view::layout_counts());
                assert!(!l
                    .cmd
                    .iter()
                    .any(|c| matches!(c,Cmd::Text(_,v,..) if v.contains("TGP"))));

                s.gpu = 0; // pending restart, discrete GPU still running
                s.details.prefs.running_gpu = 1;
                let mut l = Layout::new(true, width, 600., &s);
                let prefix = if width == 760. { "" } else { "原厂目标 " };
                text_box(&l, &format!("{prefix}PL1: 65 W | TGP: 105 W"), 0, 2);
                s.readings.factory.tgp = None;
                assert_eq!(l.refresh_live(&s).0.len(), 1);
                text_box(&l, &format!("{prefix}PL1: 65 W | TGP: — W"), 0, 2);
            }
        }
    }

    #[test]
    fn factory_updates_and_expiry_only_damage_the_same_slot() {
        let mut s = State::default();
        s.compact = Some(false);
        s.tiles = vec![TileId::Performance].try_into().unwrap();
        let mut l = narrow(&s);
        assert_eq!(l.demand.0, Demand::FACTORY);
        let before = crate::view::layout_counts();
        let slot = text_box(&l, "原厂目标 PL1: — W | TGP: — W", 0, 2);
        for (pl1, tgp, label) in [
            (Some(28), Some(100), "原厂目标 PL1: 28 W | TGP: 100 W"),
            (Some(75), None, "原厂目标 PL1: 75 W | TGP: — W"),
            (None, Some(115), "原厂目标 PL1: — W | TGP: 115 W"),
            (None, None, "原厂目标 PL1: — W | TGP: — W"),
        ] {
            s.readings.factory = crate::view::FactoryTargets { pl1, tgp };
            assert_eq!(l.refresh_live(&s).0.len(), 1);
            let r = text_box(&l, label, 0, 2);
            assert_eq!((r.x, r.y, r.w, r.h), (slot.x, slot.y, slot.w, slot.h));
            assert!(l.refresh_live(&s).0.is_empty());
            assert_eq!(before, crate::view::layout_counts());
        }
        assert!(!Layout::new(false, 386., 695., &s)
            .demand
            .has(Demand::FACTORY));
        s.scroll[1] = 240.;
        assert!(!Layout::new(true, 920., 360., &s)
            .demand
            .has(Demand::FACTORY));
    }

    #[test]
    fn reduced_factory_label_keeps_punctuation_and_integrated_omits_tgp() {
        let mut s = State::default();
        s.compact = Some(false);
        s.tiles = TileOrder::try_from(vec![TileId::Performance]).unwrap();
        let reduced = Layout::new(true, 760., 600., &s);
        let left = text_box(&reduced, "均衡", OVERVIEW_PRESET, 0);
        let right = text_box(&reduced, "PL1: — W | TGP: — W", 0, 2);
        assert!(left.x + left.w + 8. <= right.x && right.w >= 164.);
        s.integrated = true;
        s.custom = false;
        let l = narrow(&s);
        text_box(&l, "原厂目标 PL1: — W", 0, 2);
    }
}
