//! Pure classification. This module does not probe hardware.
use super::{Battery, SystemInfoSnapshot};
use openme_protocol::PluginSlot;
use PluginSlot::*;
const ROUTES: &[(&str, PluginSlot)] = &[
    ("BM5235", Baolongda),
    ("MRID6", Baolongda),
    ("P916F", Xingyao),
    ("CLEVO", Clevo),
    ("IP3", Ip3),
    ("NUC", Nuc),
    ("UMI", Umi),
    ("T140", Baolongda),
    ("ARN39", Ip3),
];
pub fn family(id: &SystemInfoSnapshot) -> Battery {
    let board = id.board_model.trim().to_ascii_uppercase();
    let model = id.system_product.trim().to_ascii_uppercase();
    let text = format!("{board} {model}");
    if (board == "GM7MPHS" && model.contains("X10TI-S"))
        || ["LEGACYMIFS", "CODE 01", "CODE01"]
            .iter()
            .any(|k| text.contains(k))
    {
        return Battery::LegacyBlocked;
    }
    if board.starts_with("WUJIE14 SERIES-PHX") {
        return Battery::ExternalPlugin(Baolongda);
    }
    for &(name, slot) in ROUTES {
        if text
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|v| v.starts_with(name))
        {
            return Battery::ExternalPlugin(slot);
        }
    }
    // Preserve the older conservative exclusion also for ambiguous embedded markers.
    if ROUTES[..5].iter().any(|(name, _)| text.contains(name)) {
        return Battery::Unsupported;
    }
    Battery::Pending
}
/// Independent of the GPU mux probe and of manufacturer fan table availability.
pub fn accepts_presets(id: &SystemInfoSnapshot, control: [u8; 4], size: Option<usize>) -> bool {
    valid_control(control)
        && !control[2..].contains(&255)
        && !legacy_project(control[0])
        && !size.is_some_and(|n| n < 80)
        && family(id) == Battery::Pending
        && [
            &id.board_model,
            &id.system_product,
            &id.cpu_name,
            &id.bios_version,
        ]
        .iter()
        .all(|v| !v.trim().is_empty())
}
pub fn legacy_project(project: u8) -> bool {
    matches!(project, 0x01..=0x08 | 0x0a)
}
pub fn valid_control([project, platform, _, _]: [u8; 4]) -> bool {
    !matches!(project, 0 | 255) && !matches!(platform, 4 | 5 | 255)
}
// Support bytes are independent feature masks. A zero mask can coexist
// with a valid threshold or a separate Support6 capability.
pub(super) fn charge_control(control: [u8; 4]) -> bool {
    valid_control(control) && !legacy_project(control[0]) && !control[2..].contains(&0xff)
}

// Temporary platform override is a separate capability. A threshold sample
// alone never grants permission to claim, retain or release the slot.
pub(super) fn override_eligible(
    id: &SystemInfoSnapshot,
    control: [u8; 4],
    size: Option<usize>,
) -> bool {
    matches!(control, [16, 0, 0xa1, 0x94 | 0xb4])
        && size == Some(180)
        && id.board_model.trim().eq_ignore_ascii_case("GM6IQ0C")
        && id
            .system_product
            .trim()
            .eq_ignore_ascii_case("JiguangX Series GM6IQ0C")
        && id.bios_version.trim().eq_ignore_ascii_case("N.1.04MRO11")
}
/// Preflight for the native EC channel. Only charge_observation can confirm
/// a usable limit from a live threshold or a supported reset signature.
pub fn classify(
    id: &SystemInfoSnapshot,
    control: [u8; 4],
    size: Option<usize>,
    stable: bool,
) -> Battery {
    if legacy_project(control[0]) || size.is_some_and(|v| v < 80) {
        return Battery::LegacyBlocked;
    }
    let route = family(id);
    if route != Battery::Pending {
        return route;
    }
    if stable
        && size.is_some_and(|n| n >= 80)
        && charge_control(control)
        && [&id.board_model, &id.system_product, &id.bios_version]
            .iter()
            .all(|v| !v.trim().is_empty())
    {
        Battery::Confirmed
    } else {
        Battery::Pending
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn q74c_protocol_family_excludes_old_external_and_invalid_controllers() {
        let mut id = gm6_id();
        id.board_model = "GM-New".into();
        id.system_product = "Tongfang".into();
        for size in [None, Some(80), Some(180)] {
            assert!(accepts_presets(&id, [29, 6, 128, 0], size));
        }
        assert!(!accepts_presets(&id, [29, 6, 128, 0], Some(79)));
        for control in [
            [0, 0, 0, 0],
            [1, 0, 128, 0],
            [16, 4, 0, 0],
            [25, 0, 255, 4],
            [26, 7, 128, 255],
        ] {
            assert!(!accepts_presets(&id, control, Some(180)));
        }
        for name in ["", "MRID6", "CODE 01", "T140"] {
            id.board_model = name.into();
            assert!(!accepts_presets(&id, [29, 6, 128, 0], Some(180)));
        }
    }
    fn gm6_id() -> SystemInfoSnapshot {
        SystemInfoSnapshot {
            board_model: "GM6IQ0C".into(),
            system_product: "JiguangX Series GM6IQ0C".into(),
            bios_version: "N.1.04MRO11".into(),
            cpu_name: "Intel".into(),
            os_caption: String::new(),
        }
    }
    #[test]
    fn q69_community_routes_allow_firmware_and_feature_variation() {
        let id = SystemInfoSnapshot {
            board_model: "Another board".into(),
            system_product: "Another product".into(),
            bios_version: "New firmware".into(),
            ..gm6_id()
        };
        for control in [
            [26, 7, 0xa1, 0x97],
            [16, 7, 0xa1, 0x94],
            [16, 0, 0xa1, 0x97],
            [16, 0, 0xa1, 0xb4],
        ] {
            for size in [80, 179, 180, 181, 256] {
                assert_eq!(
                    classify(&id, control, Some(size), true),
                    Battery::Confirmed,
                    "{control:?}"
                );
            }
        }
    }
    #[test]
    fn q69_community_separates_threshold_and_override_permissions() {
        let id = gm6_id();
        let base = [16, 0, 0xa1, 0xb4];
        for i in 0..4 {
            for value in 0..=255 {
                let mut control = base;
                control[i] = value;
                assert_eq!(
                    classify(&id, control, Some(180), true).writable(),
                    !matches!(control[0], 0..=8 | 10 | 255)
                        && !matches!(control[1], 4 | 5 | 255)
                        && control[2] != 255
                        && control[3] != 255,
                    "{control:?}"
                );
                assert_eq!(
                    override_eligible(&id, control, Some(180)),
                    matches!(control, [16, 0, 0xa1, 0x94 | 0xb4]),
                    "{control:?}"
                );
            }
        }
        for control in [
            [16, 0, 0xa1, 0x97],
            [16, 7, 0xa1, 0x94],
            [26, 7, 0xa1, 0x97],
            base,
        ] {
            assert_eq!(classify(&id, control, None, true), Battery::Pending);
            assert_eq!(
                classify(&id, control, Some(79), true),
                Battery::LegacyBlocked
            );
            assert_eq!(classify(&id, control, Some(180), false), Battery::Pending);
            for size in [None, Some(79), Some(179), Some(181)] {
                assert!(!override_eligible(&id, control, size));
            }
            for other in [
                SystemInfoSnapshot {
                    board_model: "Different".into(),
                    ..gm6_id()
                },
                SystemInfoSnapshot {
                    system_product: "Different".into(),
                    ..gm6_id()
                },
                SystemInfoSnapshot {
                    bios_version: "Different".into(),
                    ..gm6_id()
                },
            ] {
                assert!(classify(&other, control, Some(180), true).writable());
                assert!(!override_eligible(&other, control, Some(180)));
            }
            let mut empty = gm6_id();
            empty.bios_version = " ".into();
            assert_eq!(classify(&empty, control, Some(180), true), Battery::Pending);
            for &(name, slot) in ROUTES {
                let mut external = gm6_id();
                external.board_model = name.into();
                assert_eq!(
                    classify(&external, control, Some(180), true),
                    Battery::ExternalPlugin(slot)
                );
            }
        }
        for control in [
            [16, 4, 0xa1, 0x94],
            [16, 5, 0xa1, 0x94],
            [16, 255, 0xa1, 0x94],
            [16, 7, 0xa1, 0xff],
            [26, 7, 0xff, 0x97],
            [26, 7, 0xa1, 0xff],
        ] {
            assert_eq!(classify(&id, control, Some(180), true), Battery::Pending);
        }
    }
    #[test]
    fn q69_routes() {
        let mut id = gm6_id();
        let gm = [16, 0, 0xa1, 0x94];
        assert_eq!(classify(&id, gm, Some(180), true), Battery::Confirmed);
        assert_eq!(classify(&id, gm, None, true), Battery::Pending);
        assert_eq!(classify(&id, gm, Some(79), true), Battery::LegacyBlocked);
        assert_eq!(classify(&id, gm, Some(180), false), Battery::Pending);
        for p in 0..=255 {
            assert_eq!(
                classify(&id, [p, 0, 161, 148], Some(180), true) == Battery::LegacyBlocked,
                matches!(p, 1..=8 | 10)
            )
        }
        for &(name, slot) in ROUTES {
            id.board_model = name.into();
            assert_eq!(family(&id), Battery::ExternalPlugin(slot));
        }
        for (board, product) in [
            ("GM7MPHS", "X10Ti-S"),
            ("GM", "Code 01 Series"),
            ("LegacyMifs", "test"),
        ] {
            id.board_model = board.into();
            id.system_product = product.into();
            assert_eq!(family(&id), Battery::LegacyBlocked)
        }
        id.board_model = "JIAOLONG Series-X6xR55xK-B2".into();
        id.system_product = "JIAOLONG Series".into();
        id.bios_version = "N.1.40MRO56".into();
        assert_eq!(
            classify(&id, [26, 7, 161, 151], Some(180), true),
            Battery::Confirmed
        );
    }
}
