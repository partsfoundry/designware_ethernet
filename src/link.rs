//! **A resolved link, the speed and duplex a controller runs at.**
//!
//! The controller's `mac_configuration` and `start` take it, and a physical layer device
//! module produces it from the standard clause 22 registers. Nothing in it belongs to one vendor's
//! physical layer device, so it lives beside neither.

/// A link speed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LinkSpeed {
    /// 10 Mbit/s.
    TenMegabitsPerSecond,
    /// 100 Mbit/s.
    HundredMegabitsPerSecond,
    /// 1000 Mbit/s.
    OneGigabitPerSecond,
}

impl LinkSpeed {
    /// Megabits per second.
    pub const fn megabits_per_second(self) -> u32 {
        match self {
            LinkSpeed::TenMegabitsPerSecond => 10,
            LinkSpeed::HundredMegabitsPerSecond => 100,
            LinkSpeed::OneGigabitPerSecond => 1000,
        }
    }
}

/// A resolved link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Link {
    /// The speed negotiated.
    pub speed: LinkSpeed,
    /// Full duplex when true.
    pub full_duplex: bool,
}

impl Link {
    /// A link at `speed`, full duplex when `full_duplex` is true.
    pub const fn new(speed: LinkSpeed, full_duplex: bool) -> Link {
        Link { speed, full_duplex }
    }
}
