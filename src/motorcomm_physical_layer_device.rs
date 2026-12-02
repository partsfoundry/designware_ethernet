//! **The Motorcomm `YT8531`, the physical layer device on both of the board's ports**, configured for the board it is on.
//!
//! The sequence is OpenBSD's `ytphy_yt8521_init`, `ytphy_yt8531_init` and `ytphy_yt8521_update`
//! (`sys/dev/mii/ytphy.c`, revision 1.6 of 2024-03-12, commit `9d7a05f92003`, ISC license, notice
//! in the crate root). The link, speed and duplex come from the standard clause 22 registers, as
//! OpenBSD's `ukphy_status` (`sys/dev/mii/ukphy_subr.c`) reads them, with IEEE 802.3's registers
//! and OpenBSD's `mii.h` names. The part's vendor status register is not read.
//! [`MOTORCOMM_EXTENDED_SLEEP_CONTROL_1_REGISTER`] and [`MOTORCOMM_EXTENDED_CLOCK_GATING_REGISTER`]
//! spell out what the two registers are. OpenBSD's `ytphy.c` names both (`YT8511_EXT_SLEEP_CTRL`
//! and `YT8511_EXT_CLK_GATE`), and so does FreeBSD's `sys/dev/mii/mcommphy.c`
//! (`PHY_SLEEP_CONTROL1_REG` and `PHY_CLOCK_GATING_REG`, at `freebsd/freebsd-src@2ad32d3a6868`);
//! the words "sleep control 1" and "clock gating" are FreeBSD's. Each constant's documentation
//! gives the OpenBSD and FreeBSD spellings. The receive clock bit this driver clears is NetBSD's
//! (`sys/dev/mii/mcommphy.c`, revision 1.6). [`MOTORCOMM_YT8531_PHYSICAL_LAYER_DEVICE_ID`] is
//! Motorcomm's `YT8531` datasheet's (version 1.01 of 2023-06-14, tables 32 and 33); OpenBSD's
//! `miidevs` gives its organizationally unique identifier (OUI) and model. The sleep bit is named
//! by no BSD source nor that datasheet; why it is kept is at it. Every other register and bit here is OpenBSD's. Each
//! register and bit constant's documentation opens with what it is, then its source's full
//! spelling and file. The vendor tree states register values and mainline states physical
//! quantities; [`Settings::from_mainline`] converts the second to the first. A caller whose tree
//! states neither supplies its own, marked [`SettingsSource::Fallback`], and [`Settings::source`]
//! says which happened.

use crate::link::{Link, LinkSpeed};
use crate::management_data_io::{self, ManagementDataIo};

/// **The `YT8531`'s physical layer device identifier**, `PHYSICAL_LAYER_DEVICE_ID_1_REGISTER << 16 | PHYSICAL_LAYER_DEVICE_ID_2_REGISTER`:
/// the datasheet's reset values, OUI `0x13d47a` (OpenBSD `miidevs` `MOTORCOMM`), model `0x11`
/// (`YT8531`) and revision `0xb`. Matched exactly, revision included; OpenBSD matches the OUI and model.
#[doc(alias = "yt8531 identifier")]
pub const MOTORCOMM_YT8531_PHYSICAL_LAYER_DEVICE_ID: u32 = 0x4f51_e91b;

/// **Extended register address port** (`YT8511_REG_ADDR`, `ytphy.c`): write an extended register's
/// number here.
#[doc(alias = "extended register address port")]
#[doc(alias = "YT8511_REG_ADDR")]
pub(crate) const EXTENDED_REGISTER_BUS_ADDRESS_PORT: u8 = 0x1e;
/// **Extended register data port** (`YT8511_REG_DATA`, `ytphy.c`): then read or write its value
/// here.
#[doc(alias = "extended register data port")]
#[doc(alias = "YT8511_REG_DATA")]
pub(crate) const EXTENDED_REGISTER_DATA_PORT: u8 = 0x1f;

/// **Clock gate register** (`YT8511_EXT_CLK_GATE`, `ytphy.c`). FreeBSD calls it
/// `PHY_CLOCK_GATING_REG` and NetBSD `YT8521_CLOCK_GATING_REG` (both `mcommphy.c`).
#[doc(alias = "clock gating register")]
#[doc(alias = "YT8511_EXT_CLK_GATE")]
#[doc(alias = "PHY_CLOCK_GATING_REG")]
pub const MOTORCOMM_EXTENDED_CLOCK_GATING_REGISTER: u16 = 0x000c;
/// **Clock gating register, receive clock enable** (`YT8521_RX_CLK_EN`, NetBSD `mcommphy.c`). Clear
/// it to keep the receive clock running with no cable. Cleared here unconditionally, because the
/// controller's software reset does not complete without every clock from the physical layer
/// device (ST's RM0433, revision 9, `SWR` in `ETH_DMAMR`: all of its input clocks must be present),
/// and a board booted with its cable out must still reset cleanly rather than refuse. NetBSD
/// defines the bit and does not write it.
#[doc(alias = "receive clock enable")]
#[doc(alias = "YT8521_RX_CLK_EN")]
pub(crate) const CLOCK_GATING_RECEIVE_CLOCK_ENABLE: u16 = 1 << 12;
/// **Extended register, sleep control** (`YT8511_EXT_SLEEP_CTRL`, `ytphy.c`). FreeBSD calls it
/// `PHY_SLEEP_CONTROL1_REG` and NetBSD `YT8521_SLEEP_CONTROL1_REG` (both `mcommphy.c`); all three
/// name only its bit 14, the phase-locked loop kept on in sleep.
#[doc(alias = "extended register, sleep control 1")]
#[doc(alias = "YT8511_EXT_SLEEP_CTRL")]
#[doc(alias = "PHY_SLEEP_CONTROL1_REG")]
pub const MOTORCOMM_EXTENDED_SLEEP_CONTROL_1_REGISTER: u16 = 0x0027;
/// **Sleep control 1, sleep mode enable** (bit 15). Clear it to stop the physical layer device
/// entering the datasheet's link down power saving (section 4.17: after 40 seconds with no signal
/// it disables almost every circuit), which also stops its clocks. This driver clears it for
/// [`CLOCK_GATING_RECEIVE_CLOCK_ENABLE`]'s reason. The cost is the physical layer device's idle power with no cable.
#[doc(alias = "sleep mode enable")]
#[doc(alias = "link down power saving")]
pub(crate) const SLEEP_CONTROL_1_SLEEP_MODE_ENABLE: u16 = 1 << 15;
/// **Extended register, chip configuration** (`YT8521_EXT_CHIP_CONFIG`, `ytphy.c`).
#[doc(alias = "extended register, chip configuration")]
#[doc(alias = "YT8521_EXT_CHIP_CONFIG")]
pub(crate) const EXTENDED_CHIP_CONFIGURATION_REGISTER: u16 = 0xa001;
/// **Receive clock delay enable** (`YT8521_RXC_DLY_EN`, `ytphy.c`). The receive clock's extra fixed
/// delay (about 1.9 ns) is enabled.
#[doc(alias = "receive clock delay enable")]
#[doc(alias = "YT8521_RXC_DLY_EN")]
pub(crate) const RECEIVE_CLOCK_DELAY_ENABLE: u16 = 1 << 8;
/// **Chip configuration, low-dropout regulator voltage field** (`YT8521_CFG_LDO_MASK`, `ytphy.c`).
/// The reduced gigabit media independent interface (RGMII) I/O voltage the physical layer device's
/// low-dropout (LDO) regulator is strapped to.
#[doc(alias = "chip configuration, low-dropout regulator voltage field")]
#[doc(alias = "YT8521_CFG_LDO_MASK")]
pub(crate) const LOW_DROPOUT_REGULATOR_VOLTAGE_MASK: u16 = 0x3 << 4;
/// **Low-dropout regulator at 3.3 V** (`YT8521_CFG_LDO_3V3`, `ytphy.c`).
#[doc(alias = "low-dropout regulator at 3.3 v")]
#[doc(alias = "YT8521_CFG_LDO_3V3")]
pub(crate) const LOW_DROPOUT_REGULATOR_3300_MILLIVOLTS: u16 = 0;
/// **Low-dropout regulator at 2.5 V** (`YT8521_CFG_LDO_2V5`, `ytphy.c`).
#[doc(alias = "low-dropout regulator at 2.5 v")]
#[doc(alias = "YT8521_CFG_LDO_2V5")]
pub(crate) const LOW_DROPOUT_REGULATOR_2500_MILLIVOLTS: u16 = 1 << 4;
/// **Extended register, RGMII configuration 1** (`YT8521_EXT_RGMII_CONFIG1`, `ytphy.c`).
#[doc(alias = "extended register, rgmii configuration 1")]
#[doc(alias = "YT8521_EXT_RGMII_CONFIG1")]
pub(crate) const EXTENDED_REDUCED_GIGABIT_MEDIA_INDEPENDENT_INTERFACE_CONFIGURATION_1_REGISTER:
    u16 = 0xa003;
/// **Transmit clock select** (`YT8521_TX_CLK_SEL`, `ytphy.c`): set, the transmit clock is inverted.
#[doc(alias = "transmit clock select")]
#[doc(alias = "YT8521_TX_CLK_SEL")]
pub(crate) const TRANSMIT_CLOCK_SELECT: u16 = 1 << 14;
/// **Receive delay select shift** (`YT8521_RX_DELAY_SEL_SHIFT`, `ytphy.c`), in 150 ps steps.
#[doc(alias = "receive delay select shift")]
#[doc(alias = "YT8521_RX_DELAY_SEL_SHIFT")]
pub(crate) const RECEIVE_DELAY_SELECT_SHIFT: u16 = 10;
/// **Transmit delay select shift** (`YT8521_TX_DELAY_SEL_SHIFT`, `ytphy.c`), in 150 ps steps.
#[doc(alias = "transmit delay select shift")]
#[doc(alias = "YT8521_TX_DELAY_SEL_SHIFT")]
pub(crate) const TRANSMIT_DELAY_SELECT_SHIFT: u16 = 0;
/// **Extended register, pad drive strength** (`YT8521_EXT_PAD_DRIVE_STRENGTH`, `ytphy.c`).
#[doc(alias = "extended register, pad drive strength")]
#[doc(alias = "YT8521_EXT_PAD_DRIVE_STRENGTH")]
pub(crate) const EXTENDED_PAD_DRIVE_STRENGTH_REGISTER: u16 = 0xa010;
/// **RGMII receive clock drive strength shift** (`YT8531_RGMII_RXC_DS_SHIFT`, `ytphy.c`).
#[doc(alias = "rgmii receive clock drive strength shift")]
#[doc(alias = "YT8531_RGMII_RXC_DS_SHIFT")]
pub(crate) const REDUCED_GIGABIT_MEDIA_INDEPENDENT_INTERFACE_RECEIVE_CLOCK_DRIVE_STRENGTH_SHIFT:
    u16 = 13;
/// **RGMII receive data drive strength mask** (`YT8531_RGMII_RXD_DS_MASK`, `ytphy.c`): its low two
/// bits are bits 5:4, its high bit is bit 12.
#[doc(alias = "rgmii receive data drive strength mask")]
#[doc(alias = "YT8531_RGMII_RXD_DS_MASK")]
pub(crate) const REDUCED_GIGABIT_MEDIA_INDEPENDENT_INTERFACE_RECEIVE_DATA_DRIVE_STRENGTH_MASK: u16 =
    (1 << 12) | (0x3 << 4);
/// The mask's two fields share no bit, so its `|` is its `^`, which the compiler checks here; the
/// exemption of the mask's or-versus-xor mutant names this constant. The clippy lints fold the
/// literals; that is what a gate is, allowed here for exactly that reason.
#[allow(clippy::assertions_on_constants, clippy::eq_op)]
#[allow(dead_code)]
pub(crate) const RECEIVE_DATA_DRIVE_FIELDS_DO_NOT_OVERLAP: () =
    assert!((1 << 12) & (0x3 << 4) == 0);
/// **Extended register, synchronous Ethernet configuration** (`YT8521_EXT_SYNCE_CFG`, `ytphy.c`).
#[doc(alias = "extended register, synchronous ethernet configuration")]
#[doc(alias = "YT8521_EXT_SYNCE_CFG")]
pub(crate) const EXTENDED_SYNCHRONOUS_ETHERNET_CONFIGURATION_REGISTER: u16 = 0xa012;
/// **Synchronous Ethernet clock output enable** (`YT8531_EN_SYNC_E`, `ytphy.c`). Neither JH7110
/// tree asks for it, so it is cleared, as OpenBSD and NetBSD both do when
/// `motorcomm,clk-out-frequency-hz` is absent.
#[doc(alias = "synchronous ethernet clock output enable")]
#[doc(alias = "YT8531_EN_SYNC_E")]
pub(crate) const SYNCHRONOUS_ETHERNET_CLOCK_OUTPUT_ENABLE: u16 = 1 << 6;

/// **Decode the standard clause 22 registers into a link**, as OpenBSD's `ukphy_status`
/// (`sys/dev/mii/ukphy_subr.c`) does. `None` when the link is down, the physical layer device is isolated, or
/// autonegotiation has not completed. After autonegotiation the speed and duplex are the highest
/// ability the advertisement and the link partner's abilities share, 1000BASE-T first; a
/// 100BASE-T4 partner reads as 100 Mbit/s half duplex. With autonegotiation off they are the
/// forced bits of the control register.
pub(crate) const fn link_from_registers(
    basic_mode_status: u16,
    basic_mode_control: u16,
    autonegotiation_advertisement: u16,
    link_partner_abilities: u16,
    control_1000base_t: u16,
    status_1000base_t: u16,
) -> Option<Link> {
    if basic_mode_status & management_data_io::BASIC_MODE_STATUS_LINK_STATUS == 0
        || basic_mode_control & management_data_io::BASIC_MODE_CONTROL_ISOLATE != 0
    {
        return None;
    }
    if basic_mode_control & management_data_io::BASIC_MODE_CONTROL_AUTONEGOTIATION_ENABLE == 0 {
        let speed = if basic_mode_control & management_data_io::BASIC_MODE_CONTROL_SPEED_1000 != 0 {
            LinkSpeed::OneGigabitPerSecond
        } else if basic_mode_control & management_data_io::BASIC_MODE_CONTROL_SPEED_100 != 0 {
            LinkSpeed::HundredMegabitsPerSecond
        } else {
            LinkSpeed::TenMegabitsPerSecond
        };
        return Some(Link {
            speed,
            full_duplex: basic_mode_control & management_data_io::BASIC_MODE_CONTROL_FULL_DUPLEX
                != 0,
        });
    }
    if basic_mode_status & management_data_io::BASIC_MODE_STATUS_AUTONEGOTIATION_COMPLETE == 0 {
        return None;
    }
    let common = autonegotiation_advertisement & link_partner_abilities;
    let (speed, full_duplex) = if control_1000base_t
        & management_data_io::CONTROL_1000BASE_T_ADVERTISE_FULL_DUPLEX
        != 0
        && status_1000base_t
            & management_data_io::STATUS_1000BASE_T_LINK_PARTNER_FULL_DUPLEX_CAPABLE
            != 0
    {
        (LinkSpeed::OneGigabitPerSecond, true)
    } else if control_1000base_t & management_data_io::CONTROL_1000BASE_T_ADVERTISE_HALF_DUPLEX != 0
        && status_1000base_t
            & management_data_io::STATUS_1000BASE_T_LINK_PARTNER_HALF_DUPLEX_CAPABLE
            != 0
    {
        (LinkSpeed::OneGigabitPerSecond, false)
    } else if common
        & management_data_io::AUTONEGOTIATION_LINK_PARTNER_100BASE_TWISTED_PAIR_FULL_DUPLEX
        != 0
    {
        (LinkSpeed::HundredMegabitsPerSecond, true)
    } else if common
        & (management_data_io::AUTONEGOTIATION_LINK_PARTNER_100BASE_T4
            | management_data_io::AUTONEGOTIATION_LINK_PARTNER_100BASE_TWISTED_PAIR)
        != 0
    {
        (LinkSpeed::HundredMegabitsPerSecond, false)
    } else if common & management_data_io::AUTONEGOTIATION_LINK_PARTNER_10BASE_T_FULL_DUPLEX != 0 {
        (LinkSpeed::TenMegabitsPerSecond, true)
    } else if common & management_data_io::AUTONEGOTIATION_LINK_PARTNER_10BASE_T != 0 {
        (LinkSpeed::TenMegabitsPerSecond, false)
    } else {
        return None;
    };
    Some(Link { speed, full_duplex })
}

/// The 100BASE-T4 and `100BASE-TX` partner abilities share no bit, so the one `|` in
/// `link_from_registers` is its `^`, which the compiler checks here; the mutation exemption for
/// `link_from_registers` names this constant.
#[allow(dead_code)]
pub(crate) const PARTNER_HUNDRED_MEGABIT_ABILITIES_DO_NOT_OVERLAP: () = assert!(
    management_data_io::AUTONEGOTIATION_LINK_PARTNER_100BASE_T4
        & management_data_io::AUTONEGOTIATION_LINK_PARTNER_100BASE_TWISTED_PAIR
        == 0
);

/// A pad drive strength, as a tree states it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PadDriveStrength {
    /// The register code itself, 0 to 7 (the vendor tree's `rgmii_sw_dr*`).
    Code(u8),
    /// A current in microamps (mainline's `motorcomm,*-drv-microamp`), which means a different
    /// code at each I/O voltage and so is converted only once the physical layer device has said which it runs at.
    Microamps(u32),
}

/// Where a [`Settings`] came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SettingsSource {
    /// The vendor U-Boot's register-value properties.
    VendorTree,
    /// The mainline binding's picosecond and microamp properties.
    MainlineTree,
    /// Neither: the caller's own defaults for its board.
    Fallback,
}

/// **What the board wants of this physical layer device.** Build one with [`Settings::new`] from
/// a vendor tree's register values or a caller's own, or with [`Settings::from_mainline`] from
/// mainline's quantities; the struct is `#[non_exhaustive]`, so a setting added later is not a
/// break.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Settings {
    /// The receive delay select, 0 to 15, in 150 ps steps.
    pub receive_delay: u8,
    /// Whether the receive clock's extra fixed delay is on as well.
    pub receive_fixed_delay: bool,
    /// The transmit delay select, 0 to 15.
    pub transmit_delay: u8,
    /// The receive clock pad's drive.
    pub receive_clock_drive: PadDriveStrength,
    /// The receive data pads' drive.
    pub receive_data_drive: PadDriveStrength,
    /// Whether to invert the transmit clock at 10, 100 and 1000 Mbit/s, in that order.
    pub transmit_clock_inverted: [bool; 3],
    /// Which spelling this was read from.
    pub source: SettingsSource,
}

/// The receive delay at or above which the fixed extra delay is used (OpenBSD's `1900`).
const FIXED_DELAY_PICOSECONDS: u32 = 1900;
/// The delay select's step.
const STEP_PICOSECONDS: u32 = 150;

impl Settings {
    /// **Settings from their register values**, as the vendor tree states them or as a caller
    /// chooses for its board: the receive and transmit delay selects (0 to 15, in 150 ps steps),
    /// the receive clock's fixed extra delay, the two pad drives, the transmit clock inversion at
    /// 10, 100 and 1000 Mbit/s, and which spelling they came from.
    pub const fn new(
        receive_delay: u8,
        receive_fixed_delay: bool,
        transmit_delay: u8,
        receive_clock_drive: PadDriveStrength,
        receive_data_drive: PadDriveStrength,
        transmit_clock_inverted: [bool; 3],
        source: SettingsSource,
    ) -> Settings {
        Settings {
            receive_delay,
            receive_fixed_delay,
            transmit_delay,
            receive_clock_drive,
            receive_data_drive,
            transmit_clock_inverted,
            source,
        }
    }

    /// **These settings as one word**: bits 3:0 the receive delay, 4 the fixed delay, 8:5 the
    /// transmit delay, 11:9 the three clock inversions (10, 100 and 1000 Mbit/s from bit 9), 13:12
    /// the source (0 vendor, 1 mainline, 2 fallback), then the receive clock drive at bit 14 and
    /// the receive data drive at bit 39, each a tag bit (0 a code, 1 microamps) and 24 bits of
    /// value above it. `None` when a select is past its
    /// field or a drive past 24 bits, which no tree this crate parses produces.
    ///
    /// Crate-private: a word a caller stores or sends fixes its layout, and the layout has no
    /// version field. It opens only with one, in its top bits, and a layout frozen with it.
    #[allow(
        dead_code,
        reason = "kept, tested, until a caller needs the word and it gains a version"
    )]
    pub(crate) const fn to_word(self) -> Option<u64> {
        const fn drive(d: PadDriveStrength) -> Option<u64> {
            match d {
                PadDriveStrength::Code(c) => Some((c as u64) << 1),
                PadDriveStrength::Microamps(u) if u < 1 << 24 => Some((u as u64) << 1 | 1),
                PadDriveStrength::Microamps(_) => None,
            }
        }
        if self.receive_delay > 0xf || self.transmit_delay > 0xf {
            return None;
        }
        let (Some(clock), Some(data)) = (
            drive(self.receive_clock_drive),
            drive(self.receive_data_drive),
        ) else {
            return None;
        };
        let [ten, hundred, thousand] = self.transmit_clock_inverted;
        let source = match self.source {
            SettingsSource::VendorTree => 0,
            SettingsSource::MainlineTree => 1,
            SettingsSource::Fallback => 2,
        };
        Some(
            self.receive_delay as u64
                | (self.receive_fixed_delay as u64) << 4
                | (self.transmit_delay as u64) << 5
                | (ten as u64) << 9
                | (hundred as u64) << 10
                | (thousand as u64) << 11
                | source << 12
                | clock << 14
                | data << 39,
        )
    }

    /// [`Settings::to_word`]'s inverse. `None` for a source past the three.
    #[allow(
        dead_code,
        reason = "kept, tested, until a caller needs the word and it gains a version"
    )]
    pub(crate) const fn from_word(word: u64) -> Option<Settings> {
        const fn drive(bits: u64) -> PadDriveStrength {
            let value = (bits >> 1) & 0xff_ffff;
            if bits & 1 == 0 {
                PadDriveStrength::Code(value as u8)
            } else {
                PadDriveStrength::Microamps(value as u32)
            }
        }
        let source = match (word >> 12) & 0x3 {
            0 => SettingsSource::VendorTree,
            1 => SettingsSource::MainlineTree,
            2 => SettingsSource::Fallback,
            _ => return None,
        };
        let clock = (word >> 14) & 0x1ff_ffff;
        if clock & 1 == 0 && clock >> 1 > 0xff {
            return None;
        }
        let data = (word >> 39) & 0x1ff_ffff;
        if data & 1 == 0 && data >> 1 > 0xff {
            return None;
        }
        Some(Settings {
            receive_delay: (word & 0xf) as u8,
            receive_fixed_delay: word >> 4 & 1 != 0,
            transmit_delay: (word >> 5 & 0xf) as u8,
            receive_clock_drive: drive(clock),
            receive_data_drive: drive(data),
            transmit_clock_inverted: [word >> 9 & 1 != 0, word >> 10 & 1 != 0, word >> 11 & 1 != 0],
            source,
        })
    }

    /// **From mainline's quantities**, by OpenBSD's arithmetic: a receive delay at or past 1.9 ns
    /// that the fixed delay plus whole steps can make uses the fixed delay; both selects round to
    /// the nearest step. A select past the 4-bit field saturates rather than spilling into the
    /// neighboring field, which OpenBSD's shift would do. `transmit_inverted` is `None` when the
    /// tree does not say `motorcomm,tx-clk-adj-enabled`, which means "leave the bit alone" there
    /// and "not inverted" here: the bit is written either way, so it is decided rather than
    /// inherited.
    #[must_use]
    pub fn from_mainline(
        receive_picoseconds: u32,
        transmit_picoseconds: u32,
        receive_clock_microamps: u32,
        receive_data_microamps: u32,
        transmit_inverted: Option<[bool; 3]>,
    ) -> Settings {
        let (receive_picoseconds, receive_fixed_delay) = if receive_picoseconds
            >= FIXED_DELAY_PICOSECONDS
            && (receive_picoseconds - FIXED_DELAY_PICOSECONDS).is_multiple_of(STEP_PICOSECONDS)
        {
            (receive_picoseconds - FIXED_DELAY_PICOSECONDS, true)
        } else {
            (receive_picoseconds, false)
        };
        let select = |picoseconds: u32| {
            ((picoseconds.saturating_add(STEP_PICOSECONDS / 2)) / STEP_PICOSECONDS).min(0xf) as u8
        };
        Settings {
            receive_delay: select(receive_picoseconds),
            receive_fixed_delay,
            transmit_delay: select(transmit_picoseconds),
            receive_clock_drive: PadDriveStrength::Microamps(receive_clock_microamps),
            receive_data_drive: PadDriveStrength::Microamps(receive_data_microamps),
            transmit_clock_inverted: transmit_inverted.unwrap_or([false; 3]),
            source: SettingsSource::MainlineTree,
        }
    }
}

/// The fields [`Settings::to_word`] composes share no bit, each at the width the function itself
/// bounds it to (not the width a caller happens to pass): each delay select is refused above
/// `0xf`, each flag is one bit, the source is 0 to 2, and each drive is 25 bits, a code below 256
/// or microamps below `1 << 24` shifted past its tag bit. Fields share no bit exactly when their
/// sum is their `|`. The compiler checks it here, and the mutation exemptions for `to_word` name
/// this constant.
// The fields are written out inside the assertion, where no mutant reaches them, and clippy
// folds the literals and calls the comparison constant, which is the point of it.
#[allow(dead_code, clippy::eq_op, clippy::assertions_on_constants)]
pub(crate) const SETTINGS_WORD_FIELDS_DO_NOT_OVERLAP: () = assert!(
    0xf_u64
        + (1 << 4)
        + (0xf << 5)
        + (1 << 9)
        + (1 << 10)
        + (1 << 11)
        + (0x3 << 12)
        + (((1 << 25) - 1) << 14)
        + (((1 << 25) - 1) << 39)
        == 0xf_u64
            | (1 << 4)
            | (0xf << 5)
            | (1 << 9)
            | (1 << 10)
            | (1 << 11)
            | (0x3 << 12)
            | (((1 << 25) - 1) << 14)
            | (((1 << 25) - 1) << 39)
);

/// **The pad drive code for a current at a voltage**, OpenBSD's `ytphy_yt8531_ds_map`, or `None`
/// for a pair the table has no code for, which includes everything at 2.5 V. OpenBSD writes the
/// part's default of 3 for such a pair and goes on, and so does [`configure`], which says so in
/// [`Applied`]; NetBSD's `mcomm_yt8531_ds` writes the same default.
pub(crate) fn mapped_drive_code(voltage_millivolts: u32, strength: PadDriveStrength) -> Option<u8> {
    const MAP: [(u32, u32, u8); 16] = [
        (1800, 1200, 0),
        (1800, 2100, 1),
        (1800, 2700, 2),
        (1800, 2910, 3),
        (1800, 3110, 4),
        (1800, 3600, 5),
        (1800, 3970, 6),
        (1800, 4350, 7),
        (3300, 3070, 0),
        (3300, 4080, 1),
        (3300, 4370, 2),
        (3300, 4680, 3),
        (3300, 5020, 4),
        (3300, 5450, 5),
        (3300, 5740, 6),
        (3300, 6140, 7),
    ];
    match strength {
        PadDriveStrength::Code(code) => Some(code & 0x7),
        PadDriveStrength::Microamps(microamps) => MAP
            .iter()
            .find(|&&(voltage, current, _)| voltage == voltage_millivolts && current == microamps)
            .map(|&(_, _, code)| code),
    }
}

/// The I/O voltage the chip configuration word's LDO field states, in millivolts.
pub(crate) const fn strapped_voltage_millivolts(chip_configuration: u16) -> u32 {
    match chip_configuration & LOW_DROPOUT_REGULATOR_VOLTAGE_MASK {
        LOW_DROPOUT_REGULATOR_3300_MILLIVOLTS => 3300,
        LOW_DROPOUT_REGULATOR_2500_MILLIVOLTS => 2500,
        _ => 1800,
    }
}

/// Read extended register `extended`.
///
/// # Errors
///
/// [`management_data_io::Error::Timeout`] from the first
/// MDIO transaction that does not complete; nothing after it is sent.
pub fn read_extended(
    bus: &mut impl ManagementDataIo,
    physical_layer_device_bus_address: u8,
    extended: u16,
) -> Result<u16, management_data_io::Error> {
    bus.write(
        physical_layer_device_bus_address,
        EXTENDED_REGISTER_BUS_ADDRESS_PORT,
        extended,
    )?;
    bus.read(
        physical_layer_device_bus_address,
        EXTENDED_REGISTER_DATA_PORT,
    )
}

/// Write extended register `extended`.
///
/// # Errors
///
/// [`management_data_io::Error::Timeout`] from the first
/// MDIO transaction that does not complete; nothing after it is sent.
pub fn write_extended(
    bus: &mut impl ManagementDataIo,
    physical_layer_device_bus_address: u8,
    extended: u16,
    value: u16,
) -> Result<(), management_data_io::Error> {
    bus.write(
        physical_layer_device_bus_address,
        EXTENDED_REGISTER_BUS_ADDRESS_PORT,
        extended,
    )?;
    bus.write(
        physical_layer_device_bus_address,
        EXTENDED_REGISTER_DATA_PORT,
        value,
    )
}

/// Read, change and write back extended register `extended`, clearing `clear` then setting `set`.
fn modify_extended(
    bus: &mut impl ManagementDataIo,
    physical_layer_device_bus_address: u8,
    extended: u16,
    clear: u16,
    set: u16,
) -> Result<u16, management_data_io::Error> {
    // Every caller sets bits only inside the field it clears, so the `|` below adds to bits the
    // `& !clear` just emptied; the mutation exemption for this line rests on this assertion.
    debug_assert!(set & !clear == 0, "a set bit outside the cleared field");
    let value = (read_extended(bus, physical_layer_device_bus_address, extended)? & !clear) | set;
    write_extended(bus, physical_layer_device_bus_address, extended, value)?;
    Ok(value)
}

/// What [`configure`] found and wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Applied {
    /// The I/O voltage the physical layer device is strapped to.
    pub voltage_millivolts: u32,
    /// RGMII configuration 1 after the write.
    pub reduced_gigabit_media_independent_interface_configuration_1: u16,
    /// The pad drive word after the write.
    pub pad_drive: u16,
    /// The receive clock drive was a current the table has no code for at this voltage, so the
    /// part's default code 3 was written in its place.
    pub receive_clock_drive_defaulted: bool,
    /// The receive data drive was a current the table has no code for at this voltage, so the
    /// part's default code 3 was written in its place.
    pub receive_data_drive_defaulted: bool,
}

/// **Configure the physical layer device for the board**, OpenBSD's order: the receive delay enable, both delay
/// selects, the drive strengths at the voltage the physical layer device reports, the clock output off; then this
/// driver's two additions, the clocks kept running with no cable. The extended-address port is
/// restored at the end, as OpenBSD does, so a firmware access interleaved before or after finds
/// it where it left it; it is restored when a step fails too, and the step's error is the one
/// returned.
///
/// # Errors
///
/// [`management_data_io::Error::Timeout`] from the first
/// MDIO transaction that does not complete; the steps after it are not sent, and the
/// extended-address port is still restored.
pub fn configure(
    bus: &mut impl ManagementDataIo,
    physical_layer_device_bus_address: u8,
    settings: &Settings,
) -> Result<Applied, management_data_io::Error> {
    with_extended_port_restored(bus, physical_layer_device_bus_address, |bus| {
        configure_extended_registers(bus, physical_layer_device_bus_address, settings)
    })
}

/// Save the extended-address port, run `body`, and put the port back whether `body` succeeded or
/// not. `body`'s error wins over the restore's, since it is the first thing that went wrong.
fn with_extended_port_restored<Bus: ManagementDataIo, T>(
    bus: &mut Bus,
    physical_layer_device_bus_address: u8,
    body: impl FnOnce(&mut Bus) -> Result<T, management_data_io::Error>,
) -> Result<T, management_data_io::Error> {
    let saved = bus.read(
        physical_layer_device_bus_address,
        EXTENDED_REGISTER_BUS_ADDRESS_PORT,
    )?;
    let result = body(bus);
    let restored = bus.write(
        physical_layer_device_bus_address,
        EXTENDED_REGISTER_BUS_ADDRESS_PORT,
        saved,
    );
    let value = result?;
    restored?;
    Ok(value)
}

/// [`configure`]'s steps between the save and the restore of the extended-address port.
fn configure_extended_registers(
    bus: &mut impl ManagementDataIo,
    physical_layer_device_bus_address: u8,
    settings: &Settings,
) -> Result<Applied, management_data_io::Error> {
    let delay_enable = if settings.receive_fixed_delay {
        RECEIVE_CLOCK_DELAY_ENABLE
    } else {
        0
    };
    let chip = modify_extended(
        bus,
        physical_layer_device_bus_address,
        EXTENDED_CHIP_CONFIGURATION_REGISTER,
        RECEIVE_CLOCK_DELAY_ENABLE,
        delay_enable,
    )?;
    let voltage_millivolts = strapped_voltage_millivolts(chip);
    let delays = u16::from(settings.receive_delay & 0xf) << RECEIVE_DELAY_SELECT_SHIFT
        | u16::from(settings.transmit_delay & 0xf) << TRANSMIT_DELAY_SELECT_SHIFT;
    let reduced_gigabit_media_independent_interface_configuration_1 = modify_extended(
        bus,
        physical_layer_device_bus_address,
        EXTENDED_REDUCED_GIGABIT_MEDIA_INDEPENDENT_INTERFACE_CONFIGURATION_1_REGISTER,
        0xf << RECEIVE_DELAY_SELECT_SHIFT | 0xf << TRANSMIT_DELAY_SELECT_SHIFT,
        delays,
    )?;
    let receive_clock_mapped = mapped_drive_code(voltage_millivolts, settings.receive_clock_drive);
    let receive_data_mapped = mapped_drive_code(voltage_millivolts, settings.receive_data_drive);
    let receive_clock_code = u16::from(receive_clock_mapped.unwrap_or(3));
    let receive_data_code = u16::from(receive_data_mapped.unwrap_or(3));
    let pad_drive = modify_extended(
        bus,
        physical_layer_device_bus_address,
        EXTENDED_PAD_DRIVE_STRENGTH_REGISTER,
        0x7 << REDUCED_GIGABIT_MEDIA_INDEPENDENT_INTERFACE_RECEIVE_CLOCK_DRIVE_STRENGTH_SHIFT
            | REDUCED_GIGABIT_MEDIA_INDEPENDENT_INTERFACE_RECEIVE_DATA_DRIVE_STRENGTH_MASK,
        receive_clock_code
            << REDUCED_GIGABIT_MEDIA_INDEPENDENT_INTERFACE_RECEIVE_CLOCK_DRIVE_STRENGTH_SHIFT
            | (receive_data_code & 0x3) << 4
            | (receive_data_code >> 2) << 12,
    )?;
    modify_extended(
        bus,
        physical_layer_device_bus_address,
        EXTENDED_SYNCHRONOUS_ETHERNET_CONFIGURATION_REGISTER,
        SYNCHRONOUS_ETHERNET_CLOCK_OUTPUT_ENABLE,
        0,
    )?;
    modify_extended(
        bus,
        physical_layer_device_bus_address,
        MOTORCOMM_EXTENDED_CLOCK_GATING_REGISTER,
        CLOCK_GATING_RECEIVE_CLOCK_ENABLE,
        0,
    )?;
    modify_extended(
        bus,
        physical_layer_device_bus_address,
        MOTORCOMM_EXTENDED_SLEEP_CONTROL_1_REGISTER,
        SLEEP_CONTROL_1_SLEEP_MODE_ENABLE,
        0,
    )?;
    Ok(Applied {
        voltage_millivolts,
        reduced_gigabit_media_independent_interface_configuration_1,
        pad_drive,
        receive_clock_drive_defaulted: receive_clock_mapped.is_none(),
        receive_data_drive_defaulted: receive_data_mapped.is_none(),
    })
}

/// The delay and drive fields the two words compose share no bit, and the transmit delay select
/// is zero: every `|` here is its `^`, and a shift by `TRANSMIT_DELAY_SELECT_SHIFT` is the identity; the
/// compiler checks both here, and the mutation exemptions for `configure` name this constant.
#[allow(dead_code)]
pub(crate) const REDUCED_GIGABIT_MEDIA_INDEPENDENT_INTERFACE_DELAY_AND_DRIVE_FIELDS_DO_NOT_OVERLAP: () = assert!(
    (0xf << RECEIVE_DELAY_SELECT_SHIFT) & (0xf << TRANSMIT_DELAY_SELECT_SHIFT) == 0
        && (0x7 << REDUCED_GIGABIT_MEDIA_INDEPENDENT_INTERFACE_RECEIVE_CLOCK_DRIVE_STRENGTH_SHIFT)
            & REDUCED_GIGABIT_MEDIA_INDEPENDENT_INTERFACE_RECEIVE_DATA_DRIVE_STRENGTH_MASK
            == 0
        && TRANSMIT_DELAY_SELECT_SHIFT == 0
);

/// **Set the transmit clock's inversion for the speed just negotiated**, OpenBSD's
/// `ytphy_yt8521_update`. Returns the new RGMII configuration word. The extended-address port is
/// saved and restored as [`configure`] does, on failure too.
///
/// # Errors
///
/// [`management_data_io::Error::Timeout`] from the first
/// MDIO transaction that does not complete; the extended-address port is still restored.
pub fn apply_speed(
    bus: &mut impl ManagementDataIo,
    physical_layer_device_bus_address: u8,
    settings: &Settings,
    speed: LinkSpeed,
) -> Result<u16, management_data_io::Error> {
    let inverted = match speed {
        LinkSpeed::TenMegabitsPerSecond => settings.transmit_clock_inverted[0],
        LinkSpeed::HundredMegabitsPerSecond => settings.transmit_clock_inverted[1],
        LinkSpeed::OneGigabitPerSecond => settings.transmit_clock_inverted[2],
    };
    let set = if inverted { TRANSMIT_CLOCK_SELECT } else { 0 };
    with_extended_port_restored(bus, physical_layer_device_bus_address, |bus| {
        modify_extended(
            bus,
            physical_layer_device_bus_address,
            EXTENDED_REDUCED_GIGABIT_MEDIA_INDEPENDENT_INTERFACE_CONFIGURATION_1_REGISTER,
            TRANSMIT_CLOCK_SELECT,
            set,
        )
    })
}

/// **The link, if there is one**, read from the standard clause 22 registers the way OpenBSD's
/// `ukphy_status` does. The basic mode status register is read twice, because its link bit
/// latches low.
///
/// # Errors
///
/// [`management_data_io::Error::Timeout`] from the first
/// MDIO transaction that does not complete; nothing after it is sent.
pub fn read_link(
    bus: &mut impl ManagementDataIo,
    physical_layer_device_bus_address: u8,
) -> Result<Option<Link>, management_data_io::Error> {
    let bus_address = physical_layer_device_bus_address;
    let _ = bus.read(bus_address, management_data_io::BASIC_MODE_STATUS_REGISTER)?;
    let basic_mode_status =
        bus.read(bus_address, management_data_io::BASIC_MODE_STATUS_REGISTER)?;
    let basic_mode_control =
        bus.read(bus_address, management_data_io::BASIC_MODE_CONTROL_REGISTER)?;
    let autonegotiation_advertisement = bus.read(
        bus_address,
        management_data_io::AUTONEGOTIATION_ADVERTISEMENT_REGISTER,
    )?;
    let link_partner_abilities = bus.read(
        bus_address,
        management_data_io::AUTONEGOTIATION_LINK_PARTNER_ABILITIES_REGISTER,
    )?;
    let control_1000base_t =
        bus.read(bus_address, management_data_io::CONTROL_1000BASE_T_REGISTER)?;
    let status_1000base_t =
        bus.read(bus_address, management_data_io::STATUS_1000BASE_T_REGISTER)?;
    Ok(link_from_registers(
        basic_mode_status,
        basic_mode_control,
        autonegotiation_advertisement,
        link_partner_abilities,
        control_1000base_t,
        status_1000base_t,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::simulator::{PHYSICAL_LAYER_DEVICE_SETTINGS, PhysicalLayerDevice};

    #[test]
    fn a_receive_delay_the_fixed_delay_can_make_uses_it() {
        // 1.9 ns + 2 steps: OpenBSD's rule takes the fixed delay and leaves 300 ps, select 2.
        let s = Settings::from_mainline(2200, 0, 0, 0, None);
        assert!(s.receive_fixed_delay);
        assert_eq!(s.receive_delay, 2);
        // 2000 ps is not 1900 plus whole steps, so it is all select: (2000 + 75) / 150 = 13.
        let s = Settings::from_mainline(2000, 0, 0, 0, None);
        assert!(!s.receive_fixed_delay);
        assert_eq!(s.receive_delay, 13);
    }

    #[test]
    fn a_delay_too_long_for_the_field_saturates_rather_than_spilling() {
        let s = Settings::from_mainline(10_000, 10_000, 0, 0, None);
        assert_eq!((s.receive_delay, s.transmit_delay), (15, 15));
    }

    #[test]
    fn an_unknown_current_has_no_code_and_a_known_one_has_its_own() {
        assert_eq!(
            mapped_drive_code(2500, PadDriveStrength::Microamps(3970)),
            None
        );
        assert_eq!(
            mapped_drive_code(1800, PadDriveStrength::Microamps(1)),
            None
        );
        assert_eq!(
            mapped_drive_code(3300, PadDriveStrength::Microamps(6140)),
            Some(7)
        );
        assert_eq!(
            mapped_drive_code(1800, PadDriveStrength::Code(0xf)),
            Some(7)
        );
    }

    #[test]
    fn an_unknown_current_writes_the_parts_default_and_applied_says_so() {
        let mut physical_layer_device = PhysicalLayerDevice::yt8531_at_1800_millivolts();
        let settings = Settings {
            receive_clock_drive: PadDriveStrength::Microamps(1),
            receive_data_drive: PadDriveStrength::Microamps(3970),
            ..PHYSICAL_LAYER_DEVICE_SETTINGS
        };
        let a = configure(&mut physical_layer_device, 0, &settings).unwrap();
        assert!(a.receive_clock_drive_defaulted);
        assert!(!a.receive_data_drive_defaulted);
        assert_eq!(
            physical_layer_device.extended(EXTENDED_PAD_DRIVE_STRENGTH_REGISTER) >> 13,
            3
        );
        let a = configure(
            &mut physical_layer_device,
            0,
            &PHYSICAL_LAYER_DEVICE_SETTINGS,
        )
        .unwrap();
        assert!(!a.receive_clock_drive_defaulted);
        assert!(!a.receive_data_drive_defaulted);
    }

    /// A bus over the simulated device whose writes to the data port fail once `allowed` of them
    /// have gone through.
    struct FailingDataWrites {
        physical_layer_device: PhysicalLayerDevice,
        allowed: u32,
    }

    impl ManagementDataIo for FailingDataWrites {
        fn read(
            &mut self,
            physical_layer_device_bus_address: u8,
            register: u8,
        ) -> Result<u16, management_data_io::Error> {
            self.physical_layer_device
                .read(physical_layer_device_bus_address, register)
        }

        fn write(
            &mut self,
            physical_layer_device_bus_address: u8,
            register: u8,
            value: u16,
        ) -> Result<(), management_data_io::Error> {
            if register == EXTENDED_REGISTER_DATA_PORT {
                if self.allowed == 0 {
                    return Err(management_data_io::Error::Timeout {
                        physical_layer_device_bus_address,
                        register,
                    });
                }
                self.allowed -= 1;
            }
            self.physical_layer_device
                .write(physical_layer_device_bus_address, register, value)
        }
    }

    #[test]
    fn a_failed_step_still_restores_the_bus_address_port_and_returns_its_error() {
        for allowed in 0..6 {
            let mut physical_layer_device = PhysicalLayerDevice::yt8531_at_1800_millivolts();
            physical_layer_device.write_raw(EXTENDED_REGISTER_BUS_ADDRESS_PORT, 0x1234);
            let mut bus = FailingDataWrites {
                physical_layer_device,
                allowed,
            };
            assert_eq!(
                configure(&mut bus, 0, &PHYSICAL_LAYER_DEVICE_SETTINGS),
                Err(management_data_io::Error::Timeout {
                    physical_layer_device_bus_address: 0,
                    register: EXTENDED_REGISTER_DATA_PORT,
                }),
                "{allowed}"
            );
            assert_eq!(
                bus.physical_layer_device
                    .raw(EXTENDED_REGISTER_BUS_ADDRESS_PORT),
                0x1234,
                "{allowed}"
            );
        }
        let mut physical_layer_device = PhysicalLayerDevice::yt8531_at_1800_millivolts();
        physical_layer_device.write_raw(EXTENDED_REGISTER_BUS_ADDRESS_PORT, 0x1234);
        let mut bus = FailingDataWrites {
            physical_layer_device,
            allowed: 0,
        };
        assert!(
            apply_speed(
                &mut bus,
                0,
                &PHYSICAL_LAYER_DEVICE_SETTINGS,
                LinkSpeed::OneGigabitPerSecond
            )
            .is_err()
        );
        assert_eq!(
            bus.physical_layer_device
                .raw(EXTENDED_REGISTER_BUS_ADDRESS_PORT),
            0x1234
        );
    }

    #[test]
    fn the_clause_22_registers_decode_every_speed_and_duplex() {
        use management_data_io::*;
        let up = BASIC_MODE_STATUS_LINK_STATUS | BASIC_MODE_STATUS_AUTONEGOTIATION_COMPLETE;
        let advertise = AUTONEGOTIATION_LINK_PARTNER_100BASE_TWISTED_PAIR_FULL_DUPLEX
            | AUTONEGOTIATION_LINK_PARTNER_100BASE_TWISTED_PAIR
            | AUTONEGOTIATION_LINK_PARTNER_10BASE_T_FULL_DUPLEX
            | AUTONEGOTIATION_LINK_PARTNER_10BASE_T;
        let both =
            CONTROL_1000BASE_T_ADVERTISE_FULL_DUPLEX | CONTROL_1000BASE_T_ADVERTISE_HALF_DUPLEX;
        let l = |speed, full_duplex| Some(Link { speed, full_duplex });
        let decode = |basic_mode_status, link_partner_abilities, status_1000base_t| {
            link_from_registers(
                basic_mode_status,
                BASIC_MODE_CONTROL_AUTONEGOTIATION_ENABLE,
                advertise,
                link_partner_abilities,
                both,
                status_1000base_t,
            )
        };
        assert_eq!(
            decode(up, 0, STATUS_1000BASE_T_LINK_PARTNER_FULL_DUPLEX_CAPABLE),
            l(LinkSpeed::OneGigabitPerSecond, true)
        );
        assert_eq!(
            decode(up, 0, STATUS_1000BASE_T_LINK_PARTNER_HALF_DUPLEX_CAPABLE),
            l(LinkSpeed::OneGigabitPerSecond, false)
        );
        assert_eq!(
            decode(
                up,
                AUTONEGOTIATION_LINK_PARTNER_100BASE_TWISTED_PAIR_FULL_DUPLEX,
                0
            ),
            l(LinkSpeed::HundredMegabitsPerSecond, true)
        );
        assert_eq!(
            decode(up, AUTONEGOTIATION_LINK_PARTNER_100BASE_TWISTED_PAIR, 0),
            l(LinkSpeed::HundredMegabitsPerSecond, false)
        );
        assert_eq!(
            decode(up, AUTONEGOTIATION_LINK_PARTNER_100BASE_T4, 0),
            None,
            "T4 is not advertised"
        );
        assert_eq!(
            decode(up, AUTONEGOTIATION_LINK_PARTNER_10BASE_T_FULL_DUPLEX, 0),
            l(LinkSpeed::TenMegabitsPerSecond, true)
        );
        assert_eq!(
            decode(up, AUTONEGOTIATION_LINK_PARTNER_10BASE_T, 0),
            l(LinkSpeed::TenMegabitsPerSecond, false)
        );
        assert_eq!(decode(up, 0, 0), None, "nothing in common");
        // Gigabit needs both ends: a partner that does not advertise it falls back.
        assert_eq!(
            link_from_registers(
                up,
                BASIC_MODE_CONTROL_AUTONEGOTIATION_ENABLE,
                advertise,
                AUTONEGOTIATION_LINK_PARTNER_100BASE_TWISTED_PAIR_FULL_DUPLEX,
                0,
                STATUS_1000BASE_T_LINK_PARTNER_FULL_DUPLEX_CAPABLE
            ),
            l(LinkSpeed::HundredMegabitsPerSecond, true)
        );
        // Half duplex gigabit needs our half-duplex advertisement too, not only the partner's.
        assert_eq!(
            link_from_registers(
                up,
                BASIC_MODE_CONTROL_AUTONEGOTIATION_ENABLE,
                advertise,
                AUTONEGOTIATION_LINK_PARTNER_100BASE_TWISTED_PAIR_FULL_DUPLEX,
                CONTROL_1000BASE_T_ADVERTISE_FULL_DUPLEX,
                STATUS_1000BASE_T_LINK_PARTNER_HALF_DUPLEX_CAPABLE
            ),
            l(LinkSpeed::HundredMegabitsPerSecond, true)
        );
        assert_eq!(
            link_from_registers(
                up,
                BASIC_MODE_CONTROL_AUTONEGOTIATION_ENABLE,
                advertise,
                AUTONEGOTIATION_LINK_PARTNER_100BASE_TWISTED_PAIR_FULL_DUPLEX,
                CONTROL_1000BASE_T_ADVERTISE_HALF_DUPLEX,
                STATUS_1000BASE_T_LINK_PARTNER_FULL_DUPLEX_CAPABLE
            ),
            l(LinkSpeed::HundredMegabitsPerSecond, true)
        );
        // A 100BASE-T4 partner reads as 100 Mbit/s half duplex when we advertise it.
        assert_eq!(
            link_from_registers(
                up,
                BASIC_MODE_CONTROL_AUTONEGOTIATION_ENABLE,
                AUTONEGOTIATION_LINK_PARTNER_100BASE_T4,
                AUTONEGOTIATION_LINK_PARTNER_100BASE_T4,
                0,
                0
            ),
            l(LinkSpeed::HundredMegabitsPerSecond, false)
        );
    }

    #[test]
    fn a_link_that_is_down_or_still_negotiating_decodes_to_none() {
        use management_data_io::*;
        let all = AUTONEGOTIATION_LINK_PARTNER_100BASE_TWISTED_PAIR_FULL_DUPLEX
            | AUTONEGOTIATION_LINK_PARTNER_100BASE_TWISTED_PAIR
            | AUTONEGOTIATION_LINK_PARTNER_10BASE_T_FULL_DUPLEX
            | AUTONEGOTIATION_LINK_PARTNER_10BASE_T;
        let go = |basic_mode_status, basic_mode_control| {
            link_from_registers(basic_mode_status, basic_mode_control, all, all, 0, 0)
        };
        assert_eq!(
            go(
                BASIC_MODE_STATUS_AUTONEGOTIATION_COMPLETE,
                BASIC_MODE_CONTROL_AUTONEGOTIATION_ENABLE
            ),
            None,
            "link down"
        );
        assert_eq!(
            go(
                BASIC_MODE_STATUS_LINK_STATUS,
                BASIC_MODE_CONTROL_AUTONEGOTIATION_ENABLE
            ),
            None,
            "negotiation running"
        );
        assert_eq!(
            go(
                BASIC_MODE_STATUS_LINK_STATUS | BASIC_MODE_STATUS_AUTONEGOTIATION_COMPLETE,
                BASIC_MODE_CONTROL_AUTONEGOTIATION_ENABLE | BASIC_MODE_CONTROL_ISOLATE
            ),
            None
        );
    }

    #[test]
    fn with_negotiation_off_the_forced_bits_decide() {
        use management_data_io::*;
        let up = BASIC_MODE_STATUS_LINK_STATUS;
        let l = |speed, full_duplex| Some(Link { speed, full_duplex });
        let go = |basic_mode_control| link_from_registers(up, basic_mode_control, 0, 0, 0, 0);
        assert_eq!(
            go(BASIC_MODE_CONTROL_SPEED_1000 | BASIC_MODE_CONTROL_FULL_DUPLEX),
            l(LinkSpeed::OneGigabitPerSecond, true)
        );
        assert_eq!(
            go(BASIC_MODE_CONTROL_SPEED_100),
            l(LinkSpeed::HundredMegabitsPerSecond, false)
        );
        assert_eq!(go(0), l(LinkSpeed::TenMegabitsPerSecond, false));
    }

    #[test]
    fn configure_writes_the_boards_registers_and_restores_the_bus_address_port() {
        let mut physical_layer_device = PhysicalLayerDevice::yt8531_at_1800_millivolts();
        physical_layer_device.write_raw(EXTENDED_REGISTER_BUS_ADDRESS_PORT, 0x1234);
        let a = configure(
            &mut physical_layer_device,
            0,
            &PHYSICAL_LAYER_DEVICE_SETTINGS,
        )
        .unwrap();
        assert_eq!(a.voltage_millivolts, 1800);
        assert_eq!(
            physical_layer_device.extended(
                EXTENDED_REDUCED_GIGABIT_MEDIA_INDEPENDENT_INTERFACE_CONFIGURATION_1_REGISTER
            ) & 0x3c0f,
            0xa << 10 | 0xa
        );
        assert_eq!(
            physical_layer_device.extended(EXTENDED_PAD_DRIVE_STRENGTH_REGISTER) >> 13,
            6
        );
        assert_eq!(
            physical_layer_device.extended(EXTENDED_PAD_DRIVE_STRENGTH_REGISTER)
                & REDUCED_GIGABIT_MEDIA_INDEPENDENT_INTERFACE_RECEIVE_DATA_DRIVE_STRENGTH_MASK,
            3 << 4
        );
        assert_eq!(
            physical_layer_device.extended(EXTENDED_CHIP_CONFIGURATION_REGISTER)
                & RECEIVE_CLOCK_DELAY_ENABLE,
            0
        );
        assert_eq!(
            physical_layer_device.extended(EXTENDED_SYNCHRONOUS_ETHERNET_CONFIGURATION_REGISTER)
                & SYNCHRONOUS_ETHERNET_CLOCK_OUTPUT_ENABLE,
            0
        );
        assert_eq!(
            physical_layer_device.extended(MOTORCOMM_EXTENDED_SLEEP_CONTROL_1_REGISTER)
                & SLEEP_CONTROL_1_SLEEP_MODE_ENABLE,
            0
        );
        assert_eq!(
            physical_layer_device.extended(MOTORCOMM_EXTENDED_CLOCK_GATING_REGISTER)
                & CLOCK_GATING_RECEIVE_CLOCK_ENABLE,
            0
        );
        assert_eq!(
            physical_layer_device.raw(EXTENDED_REGISTER_BUS_ADDRESS_PORT),
            0x1234
        );
    }

    #[test]
    fn a_drive_code_with_its_high_bit_set_lands_in_bit_twelve() {
        let mut physical_layer_device = PhysicalLayerDevice::yt8531_at_1800_millivolts();
        let s = Settings {
            receive_data_drive: PadDriveStrength::Code(7),
            ..PHYSICAL_LAYER_DEVICE_SETTINGS
        };
        configure(&mut physical_layer_device, 0, &s).unwrap();
        assert_eq!(
            physical_layer_device.extended(EXTENDED_PAD_DRIVE_STRENGTH_REGISTER)
                & REDUCED_GIGABIT_MEDIA_INDEPENDENT_INTERFACE_RECEIVE_DATA_DRIVE_STRENGTH_MASK,
            1 << 12 | 3 << 4
        );
    }

    #[test]
    fn the_link_reads_none_until_a_cable_resolves_it() {
        let mut physical_layer_device = PhysicalLayerDevice::yt8531_at_1800_millivolts();
        assert_eq!(read_link(&mut physical_layer_device, 0).unwrap(), None);
        assert!(!management_data_io::is_link_up(&mut physical_layer_device, 0).unwrap());
        let gigabit = Link {
            speed: LinkSpeed::OneGigabitPerSecond,
            full_duplex: true,
        };
        physical_layer_device.set_link(Some(gigabit));
        assert_eq!(
            read_link(&mut physical_layer_device, 0).unwrap(),
            Some(gigabit)
        );
        assert!(management_data_io::is_link_up(&mut physical_layer_device, 0).unwrap());
    }

    #[test]
    fn the_transmit_clock_inverts_per_speed() {
        let mut physical_layer_device = PhysicalLayerDevice::yt8531_at_1800_millivolts();
        let s = Settings {
            transmit_clock_inverted: [false, false, true],
            ..PHYSICAL_LAYER_DEVICE_SETTINGS
        };
        apply_speed(
            &mut physical_layer_device,
            0,
            &s,
            LinkSpeed::OneGigabitPerSecond,
        )
        .unwrap();
        assert_ne!(
            physical_layer_device.extended(
                EXTENDED_REDUCED_GIGABIT_MEDIA_INDEPENDENT_INTERFACE_CONFIGURATION_1_REGISTER
            ) & TRANSMIT_CLOCK_SELECT,
            0
        );
        apply_speed(
            &mut physical_layer_device,
            0,
            &s,
            LinkSpeed::HundredMegabitsPerSecond,
        )
        .unwrap();
        assert_eq!(
            physical_layer_device.extended(
                EXTENDED_REDUCED_GIGABIT_MEDIA_INDEPENDENT_INTERFACE_CONFIGURATION_1_REGISTER
            ) & TRANSMIT_CLOCK_SELECT,
            0
        );
    }
    /// The extended registers' bits, written out: the simulated physical layer device reads the same names, so only a
    /// literal tells a misplaced bit from a right one. The first is NetBSD's `mcommphy.c`, the
    /// second is named by no BSD source (see its constant) and the other four are OpenBSD's
    /// `ytphy.c`, and every source that names a bit puts it here.
    #[test]
    fn the_extended_register_bits_are_motorcomms() {
        assert_eq!(
            [
                CLOCK_GATING_RECEIVE_CLOCK_ENABLE,
                SLEEP_CONTROL_1_SLEEP_MODE_ENABLE,
                RECEIVE_CLOCK_DELAY_ENABLE,
                LOW_DROPOUT_REGULATOR_2500_MILLIVOLTS,
                REDUCED_GIGABIT_MEDIA_INDEPENDENT_INTERFACE_RECEIVE_DATA_DRIVE_STRENGTH_MASK,
                SYNCHRONOUS_ETHERNET_CLOCK_OUTPUT_ENABLE,
            ],
            [0x1000, 0x8000, 0x0100, 0x0010, 0x1030, 0x0040]
        );
    }

    /// The identifier is the datasheet's three fields: OpenBSD's `miidevs` organizationally unique
    /// identifier for Motorcomm and model for the `YT8531`, then the datasheet's revision.
    #[test]
    fn the_identifier_is_motorcomms_unique_identifier_model_and_revision() {
        let high = MOTORCOMM_YT8531_PHYSICAL_LAYER_DEVICE_ID >> 16;
        let low = MOTORCOMM_YT8531_PHYSICAL_LAYER_DEVICE_ID & 0xffff;
        assert_eq!((high << 6) | (low >> 10), 0x13_d47a);
        assert_eq!((low >> 4) & 0x3f, 0x11);
        assert_eq!(low & 0xf, 0xb);
    }

    #[test]
    fn each_speed_is_its_megabits() {
        assert_eq!(
            [
                LinkSpeed::TenMegabitsPerSecond,
                LinkSpeed::HundredMegabitsPerSecond,
                LinkSpeed::OneGigabitPerSecond
            ]
            .map(LinkSpeed::megabits_per_second),
            [10, 100, 1000]
        );
    }

    /// Each LDO strap, whatever the bits around the field hold.
    #[test]
    fn the_low_dropout_regulator_field_alone_names_the_voltage() {
        assert_eq!(strapped_voltage_millivolts(0), 3300);
        assert_eq!(strapped_voltage_millivolts(0xffcf), 3300);
        assert_eq!(strapped_voltage_millivolts(0x0010), 2500);
        assert_eq!(strapped_voltage_millivolts(0x0020), 1800);
        assert_eq!(strapped_voltage_millivolts(0x0030), 1800);
    }

    /// A delay rounds to the nearest 150 ps step: 1450 ps is nearer 1500 than 1350.
    #[test]
    fn a_delay_rounds_to_the_nearest_step() {
        let s = Settings::from_mainline(1450, 1420, 0, 0, None);
        assert_eq!((s.receive_delay, s.transmit_delay), (10, 9));
    }

    /// `configure` replaces both delay fields and leaves the rest of the RGMII word, and writes
    /// the drive codes into a pad word that held nothing, so a stray bit would show.
    #[test]
    fn configure_replaces_the_delay_and_drive_fields_and_nothing_else() {
        let mut physical_layer_device = PhysicalLayerDevice::yt8531_at_1800_millivolts();
        write_extended(
            &mut physical_layer_device,
            0,
            EXTENDED_REDUCED_GIGABIT_MEDIA_INDEPENDENT_INTERFACE_CONFIGURATION_1_REGISTER,
            0xffff,
        )
        .unwrap();
        write_extended(
            &mut physical_layer_device,
            0,
            EXTENDED_PAD_DRIVE_STRENGTH_REGISTER,
            0,
        )
        .unwrap();
        let s = Settings {
            receive_data_drive: PadDriveStrength::Code(7),
            ..PHYSICAL_LAYER_DEVICE_SETTINGS
        };
        let a = configure(&mut physical_layer_device, 0, &s).unwrap();
        // 0xffff with bits 13:10 and 3:0 replaced by 0xa each.
        assert_eq!(
            a.reduced_gigabit_media_independent_interface_configuration_1,
            0xebfa
        );
        // Clock drive 6 in bits 15:13; data drive 7 as 0b11 in bits 5:4 and 0b1 in bit 12.
        assert_eq!(a.pad_drive, 0xd030);
        assert_eq!(
            physical_layer_device.extended(EXTENDED_PAD_DRIVE_STRENGTH_REGISTER),
            0xd030
        );
    }

    /// Settings with every field at its smallest, the word zero.
    fn all_zero_settings() -> Settings {
        Settings {
            receive_delay: 0,
            receive_fixed_delay: false,
            transmit_delay: 0,
            receive_clock_drive: PadDriveStrength::Code(0),
            receive_data_drive: PadDriveStrength::Code(0),
            transmit_clock_inverted: [false; 3],
            source: SettingsSource::VendorTree,
        }
    }

    /// Each field of the word stands alone and at its largest, and each limit holds exactly: the
    /// selects stop at 15, a code at 255, a microamp value at 2^24 - 1, and no field leaks into
    /// its neighbor.
    #[test]
    fn each_field_of_the_settings_word_stands_alone_at_its_limit() {
        let base = all_zero_settings();
        assert_eq!(base.to_word(), Some(0));
        assert_eq!(Settings::from_word(0), Some(base));
        let single_bits = [
            (
                Settings {
                    receive_delay: 0xf,
                    ..base
                },
                0xf,
            ),
            (
                Settings {
                    receive_fixed_delay: true,
                    ..base
                },
                1 << 4,
            ),
            (
                Settings {
                    transmit_delay: 0xf,
                    ..base
                },
                0xf << 5,
            ),
            (
                Settings {
                    transmit_clock_inverted: [true, false, false],
                    ..base
                },
                1 << 9,
            ),
            (
                Settings {
                    transmit_clock_inverted: [false, true, false],
                    ..base
                },
                1 << 10,
            ),
            (
                Settings {
                    transmit_clock_inverted: [false, false, true],
                    ..base
                },
                1 << 11,
            ),
            (
                Settings {
                    source: SettingsSource::MainlineTree,
                    ..base
                },
                1 << 12,
            ),
            (
                Settings {
                    source: SettingsSource::Fallback,
                    ..base
                },
                2 << 12,
            ),
            (
                Settings {
                    receive_clock_drive: PadDriveStrength::Code(0xff),
                    ..base
                },
                0xff << 15,
            ),
            (
                Settings {
                    receive_data_drive: PadDriveStrength::Code(0xff),
                    ..base
                },
                0xff << 40,
            ),
            (
                Settings {
                    receive_clock_drive: PadDriveStrength::Microamps((1 << 24) - 1),
                    ..base
                },
                (((1 << 24) - 1) << 15) | 1 << 14,
            ),
            (
                Settings {
                    receive_data_drive: PadDriveStrength::Microamps((1 << 24) - 1),
                    ..base
                },
                (((1u64 << 24) - 1) << 40) | 1 << 39,
            ),
        ];
        for (settings, word) in single_bits {
            assert_eq!(settings.to_word(), Some(word), "{settings:?}");
            assert_eq!(Settings::from_word(word), Some(settings), "{word:#x}");
        }
    }

    /// Each limit holds exactly: the selects stop at 15, the microamp values at 2^24 - 1, and a
    /// drive code at 255.
    #[test]
    fn each_limit_of_the_settings_word_refuses_one_past_it() {
        let base = all_zero_settings();
        for (settings, why) in [
            (
                Settings {
                    receive_delay: 0x10,
                    ..base
                },
                "receive delay past 15",
            ),
            (
                Settings {
                    transmit_delay: 0x10,
                    ..base
                },
                "transmit delay past 15",
            ),
            (
                Settings {
                    receive_clock_drive: PadDriveStrength::Microamps(1 << 24),
                    ..base
                },
                "clock microamps past 24 bits",
            ),
            (
                Settings {
                    receive_data_drive: PadDriveStrength::Microamps(1 << 24),
                    ..base
                },
                "data microamps past 24 bits",
            ),
        ] {
            assert_eq!(settings.to_word(), None, "{why}");
        }
        assert_eq!(
            Settings::from_word(0x100 << 15),
            None,
            "a clock code past 255"
        );
        assert_eq!(
            Settings::from_word(0x100u64 << 40),
            None,
            "a data code past 255"
        );
    }

    /// Settings survive the word a spawner hands them in, for each source and each drive form,
    /// and the word refuses what it cannot carry rather than truncating it.
    #[test]
    fn settings_survive_their_word_and_refuse_what_it_cannot_carry() {
        let mainline = Settings::from_mainline(2200, 1500, 3970, 2910, Some([false, true, true]));
        for s in [PHYSICAL_LAYER_DEVICE_SETTINGS, mainline] {
            let word = s.to_word().unwrap();
            assert_eq!(Settings::from_word(word), Some(s));
        }
        let vendor = Settings {
            source: SettingsSource::VendorTree,
            receive_clock_drive: PadDriveStrength::Code(7),
            ..PHYSICAL_LAYER_DEVICE_SETTINGS
        };
        assert_eq!(Settings::from_word(vendor.to_word().unwrap()), Some(vendor));
        let too_far = Settings {
            receive_data_drive: PadDriveStrength::Microamps(1 << 24),
            ..mainline
        };
        assert_eq!(too_far.to_word(), None);
        let past_field = Settings {
            transmit_delay: 0x10,
            ..mainline
        };
        assert_eq!(past_field.to_word(), None);
        let word = PHYSICAL_LAYER_DEVICE_SETTINGS.to_word().unwrap();
        assert_eq!(
            Settings::from_word(word | 0x3 << 12),
            None,
            "no fourth source"
        );
    }
}
