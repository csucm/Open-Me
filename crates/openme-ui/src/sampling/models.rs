//! Synthetic model declarations for isolated sampling only.
pub(crate) struct Power {
    pl1: [Option<u16>; 3],
    pub gpu: Option<(&'static str, u16, u16)>,
}
impl Power {
    pub fn pl1(&self, mode: usize) -> Option<u16> {
        self.pl1.get(mode).copied().flatten()
    }
}
pub(crate) fn power(profile: usize) -> Power {
    match profile {
        0 => Power {
            pl1: [Some(28), Some(45), Some(75)],
            gpu: Some(("RTX 40 (isolated)", 100, 115)),
        },
        1 => Power {
            pl1: [Some(22), Some(52), Some(85)],
            gpu: Some(("RTX 50 (isolated)", 115, 140)),
        },
        2 => Power {
            pl1: [Some(15), Some(32), None],
            gpu: None,
        },
        _ => Power {
            pl1: [None; 3],
            gpu: None,
        },
    }
}
