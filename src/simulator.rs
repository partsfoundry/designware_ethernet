//! **A simulated controller, physical layer device and memory system**, for the host tests.
//!
//! This is the crate's reading of the hardware, not the hardware: the descriptor and tail-pointer
//! behavior follows OpenBSD's driver and the register header it is built on, and where the real
//! controller does more (prefetching descriptors, the transaction layer queue memories, timing) the simulation does the
//! least that still lets a wrong driver fail. Its one unusual part is [`Memory`], which can model
//! a CPU cache the device does not snoop, so the coherence probe can be shown to tell the
//! directions apart.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::vec;
use std::vec::Vec;

use crate::link::{Link, LinkSpeed};
use crate::management_data_io::{self, ManagementDataIo};
use crate::motorcomm_physical_layer_device::{PadDriveStrength, Settings, SettingsSource};
use crate::network_interface_controller::{self as controller, BusConfiguration, Identity};
use crate::{
    DirectMemoryAccessRegion, Hardware, RECEIVE_DESCRIPTOR_WORD_3_ERROR_SUMMARY,
    RECEIVE_DESCRIPTOR_WORD_3_FIRST_DESCRIPTOR, RECEIVE_DESCRIPTOR_WORD_3_LAST_DESCRIPTOR,
    RECEIVE_DESCRIPTOR_WORD_3_OWNED_BY_DEVICE, SizedDirectMemoryAccessRegion,
    TRANSMIT_DESCRIPTOR_WORD_2_BUFFER_1_LENGTH_BYTES_MASK,
    TRANSMIT_DESCRIPTOR_WORD_2_INTERRUPT_ON_COMPLETION, TRANSMIT_DESCRIPTOR_WORD_3_OWNED_BY_DEVICE,
    Tails, layout, motorcomm_physical_layer_device, registers,
};
use memory_address_kinds::VirtualDeviceAddress;

const LINE: u64 = 64;

/// The bus configuration the tests program: fixed bursts of 16 beats on each channel, threshold
/// mode, every system bus burst length from 32 to 256 beats, 15 outstanding requests each way, and
/// an MDIO clock range other than the default, so a test sees the bring-up pass it on.
pub(crate) const BUS_CONFIGURATION: BusConfiguration = BusConfiguration {
    fixed_burst: true,
    channel_burst_beats_times_8: false,
    transmit_channel_burst_beats: 16,
    receive_channel_burst_beats: 16,
    threshold_mode: true,
    bus_burst_beats_permitted:
        registers::DIRECT_MEMORY_ACCESS_SYSTEM_BUS_MODE_BURST_256_BEATS_PERMITTED
            | registers::DIRECT_MEMORY_ACCESS_SYSTEM_BUS_MODE_BURST_128_BEATS_PERMITTED
            | registers::DIRECT_MEMORY_ACCESS_SYSTEM_BUS_MODE_BURST_64_BEATS_PERMITTED
            | registers::DIRECT_MEMORY_ACCESS_SYSTEM_BUS_MODE_BURST_32_BEATS_PERMITTED,
    read_outstanding: 0xf,
    write_outstanding: 0xf,
    management_data_io_clock_range: crate::management_data_io::ClockRange::From250To300Megahertz,
};

/// The physical layer device settings the tests configure, as a caller's own defaults
/// ([`SettingsSource::Fallback`]): delay selects of 10 each way, receive clock and data drive codes
/// 6 and 3, and the transmit clock inverted at every speed.
pub(crate) const PHYSICAL_LAYER_DEVICE_SETTINGS: Settings = Settings {
    receive_delay: 0xa,
    receive_fixed_delay: false,
    transmit_delay: 0xa,
    receive_clock_drive: PadDriveStrength::Code(6),
    receive_data_drive: PadDriveStrength::Code(3),
    transmit_clock_inverted: [true, true, true],
    source: SettingsSource::Fallback,
};

/// How the CPU's view of memory relates to the device's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// One view: what the CPU wrote the device reads, and the reverse.
    Coherent,
    /// A write-back cache the device neither snoops nor is cleaned for: CPU stores stay in the
    /// cache, so the device reads what was in memory before.
    WriteBackUnsnooped,
    /// A write-through cache the device does not invalidate: CPU stores reach memory, but a line
    /// the CPU has touched keeps answering its reads after the device writes memory under it.
    WriteThroughUnsnooped,
}

/// The DMA region's memory, seen from the CPU and from the device.
pub(crate) struct Memory {
    base: u64,
    dram: RefCell<Vec<u8>>,
    cache: RefCell<BTreeMap<u64, [u8; LINE as usize]>>,
    mode: Mode,
}

impl Memory {
    fn new(base: u64, mode: Mode) -> Memory {
        Memory {
            base,
            dram: RefCell::new(vec![0; Cpu::REGION_BYTES as usize]),
            cache: RefCell::new(BTreeMap::new()),
            mode,
        }
    }
    /// A machine whose device and CPU share one view of memory.
    pub(crate) fn coherent(base: u64) -> Memory {
        Memory::new(base, Mode::Coherent)
    }
    /// A machine whose device cannot see the CPU's writes.
    pub(crate) fn write_back_unsnooped(base: u64) -> Memory {
        Memory::new(base, Mode::WriteBackUnsnooped)
    }
    /// A machine whose CPU cannot see the device's writes.
    pub(crate) fn write_through_unsnooped(base: u64) -> Memory {
        Memory::new(base, Mode::WriteThroughUnsnooped)
    }

    fn line(&self, offset: u64) -> [u8; LINE as usize] {
        let start = (offset / LINE * LINE) as usize;
        let mut l = [0; LINE as usize];
        l.copy_from_slice(&self.dram.borrow()[start..start + LINE as usize]);
        l
    }

    /// The CPU reads `out.len()` bytes at `offset`, a cache line at a time.
    fn cpu_read(&self, offset: u64, out: &mut [u8]) {
        let mut done = 0;
        while done < out.len() {
            let at = offset + done as u64;
            let within = (at % LINE) as usize;
            let count = (LINE as usize - within).min(out.len() - done);
            let line = self.cpu_line(at);
            out[done..done + count].copy_from_slice(&line[within..within + count]);
            done += count;
        }
    }

    /// The CPU writes `source` at `offset`, a cache line at a time.
    fn cpu_write(&self, offset: u64, source: &[u8]) {
        let mut done = 0;
        while done < source.len() {
            let at = offset + done as u64;
            let within = (at % LINE) as usize;
            let count = (LINE as usize - within).min(source.len() - done);
            let mut cache = self.cache.borrow_mut();
            let line = cache.entry(at / LINE).or_insert_with(|| self.line(at));
            line[within..within + count].copy_from_slice(&source[done..done + count]);
            if self.mode == Mode::WriteThroughUnsnooped {
                let start = at as usize;
                self.dram.borrow_mut()[start..start + count]
                    .copy_from_slice(&source[done..done + count]);
            }
            done += count;
        }
    }

    /// The CPU's view of the line holding `offset`: its cached copy, or memory's, which it keeps.
    fn cpu_line(&self, offset: u64) -> [u8; LINE as usize] {
        let mut cache = self.cache.borrow_mut();
        *cache
            .entry(offset / LINE)
            .or_insert_with(|| self.line(offset))
    }

    fn offset(&self, physical_address: u64, length: usize) -> Option<u64> {
        let offset = physical_address.checked_sub(self.base)?;
        (offset + length as u64 <= Cpu::REGION_BYTES).then_some(offset)
    }

    /// The device reads `out.len()` bytes at `physical_address`, from memory, never from the CPU's
    /// cache.
    fn device_read(&self, physical_address: u64, out: &mut [u8]) {
        let offset = self
            .offset(physical_address, out.len())
            .expect("device read outside the region") as usize;
        out.copy_from_slice(&self.dram.borrow()[offset..offset + out.len()]);
    }

    /// The device writes `source` at `physical_address`, to memory.
    fn device_write(&self, physical_address: u64, source: &[u8]) {
        let offset = self
            .offset(physical_address, source.len())
            .expect("device write outside the region") as usize;
        self.dram.borrow_mut()[offset..offset + source.len()].copy_from_slice(source);
    }
}

/// The CPU's handle on the region.
#[derive(Clone)]
pub(crate) struct Cpu(Rc<Memory>);

// SAFETY: the simulated device reaches the memory only through `Memory::device_read` and
// `Memory::device_write`, at `base` plus the offset, which is the address this reports; the memory
// is a vector of `REGION_BYTES`, held by the `Rc` for as long as any handle lives; nothing
// but these methods and the simulated device touches it; and no compiler optimization can fold
// the accesses, since every one goes through a `RefCell`.
#[allow(unsafe_code)]
unsafe impl DirectMemoryAccessRegion for Cpu {
    fn direct_memory_access_bus_address(&self) -> VirtualDeviceAddress {
        VirtualDeviceAddress::new(self.0.base)
    }
    fn read_u64(&self, offset: u64) -> u64 {
        let mut b = [0; 8];
        self.read_bytes(offset, &mut b);
        u64::from_le_bytes(b)
    }
    fn write_u64(&mut self, offset: u64, value: u64) {
        self.write_bytes(offset, &value.to_le_bytes());
    }
    fn read_bytes(&self, offset: u64, out: &mut [u8]) {
        assert!(
            offset + out.len() as u64 <= Self::REGION_BYTES,
            "read outside the region"
        );
        if self.0.mode == Mode::Coherent {
            // The device and the CPU share one view, so the bytes are memory's: one copy, not a
            // look at a time, which Miri takes minutes to interpret across a whole region.
            let start = offset as usize;
            out.copy_from_slice(&self.0.dram.borrow()[start..start + out.len()]);
            return;
        }
        self.0.cpu_read(offset, out);
    }
    fn write_bytes(&mut self, offset: u64, source: &[u8]) {
        assert!(
            offset + source.len() as u64 <= Self::REGION_BYTES,
            "write outside the region"
        );
        if self.0.mode == Mode::Coherent {
            let start = offset as usize;
            self.0.dram.borrow_mut()[start..start + source.len()].copy_from_slice(source);
            return;
        }
        self.0.cpu_write(offset, source);
    }
}

/// The registers and the state the device keeps beside them, shared by the controller and every
/// [`Channel`] handle on its DMA page, as the real registers are shared by every mapping of them.
#[derive(Default)]
struct Shared {
    registers: BTreeMap<u32, u32>,
    receive_cursor: u16,
    transmit_cursor: u16,
    barriers: usize,
    /// Clearing a start bit stops nothing: the channel never reports itself stopped.
    ignores_stop: bool,
    /// How many reads of the status register a stopping channel takes to report itself stopped.
    stop_reads: u32,
    /// The process-stopped bits of channels told to stop that have not yet reported it, and the
    /// status reads left before they do.
    stopping: (u32, u32),
    /// The microseconds every [`Channel`] handle has been asked to wait, in all.
    channel_delayed_microseconds: u64,
}

impl Shared {
    fn register(&self, offset: u32) -> u32 {
        self.registers.get(&offset).copied().unwrap_or(0)
    }

    /// A register read as the DMA page answers it: a read of the status register counts down a
    /// stop under way, and once it reaches zero the stopping channels report themselves stopped.
    fn read(&mut self, offset: u32) -> u32 {
        if offset == registers::CHANNEL_STATUS_REGISTER && self.stopping.0 != 0 {
            if self.stopping.1 == 0 {
                *self.registers.entry(offset).or_insert(0) |= self.stopping.0;
                self.stopping.0 = 0;
            } else {
                self.stopping.1 -= 1;
            }
        }
        self.register(offset)
    }

    /// A register write as the DMA page answers it: the status register is write-one-to-clear,
    /// clearing a channel's start bit stops it and raises its process-stopped bit, and writing a
    /// ring's base sends that channel back to the ring's first descriptor.
    fn write(&mut self, offset: u32, value: u32) {
        match offset {
            registers::CHANNEL_STATUS_REGISTER => {
                let s = self.register(offset) & !value;
                self.registers.insert(offset, s);
                return;
            }
            registers::CHANNEL_RECEIVE_CONTROL_REGISTER
            | registers::CHANNEL_TRANSMIT_CONTROL_REGISTER => {
                let (start, stopped) = if offset == registers::CHANNEL_RECEIVE_CONTROL_REGISTER {
                    (
                        registers::CHANNEL_RECEIVE_CONTROL_START_RECEIVE,
                        registers::CHANNEL_STATUS_RECEIVE_PROCESS_STOPPED,
                    )
                } else {
                    (
                        registers::CHANNEL_TRANSMIT_CONTROL_START_TRANSMISSION,
                        registers::CHANNEL_STATUS_TRANSMIT_PROCESS_STOPPED,
                    )
                };
                if self.register(offset) & start != 0 && value & start == 0 && !self.ignores_stop {
                    self.stopping = (self.stopping.0 | stopped, self.stop_reads);
                    self.read(registers::CHANNEL_STATUS_REGISTER);
                }
            }
            registers::CHANNEL_RECEIVE_DESCRIPTOR_LIST_BASE_PHYSICAL_ADDRESS_LOW_REGISTER => {
                self.receive_cursor = 0;
            }
            registers::CHANNEL_TRANSMIT_DESCRIPTOR_LIST_BASE_PHYSICAL_ADDRESS_LOW_REGISTER => {
                self.transmit_cursor = 0;
            }
            _ => {}
        }
        self.registers.insert(offset, value);
    }
}

/// **A handle on the controller's DMA register page**: what a network-stack half holds. Its
/// [`Hardware`] reaches only that page, its tail writes are the page's tail registers, and it
/// counts barriers. The simulated device moves only when the controller steps.
pub(crate) struct Channel {
    shared: Rc<RefCell<Shared>>,
}

impl Channel {
    fn assert_on_the_page(offset: u32) {
        assert!(
            (registers::DIRECT_MEMORY_ACCESS_REGISTER_PAGE_OFFSET_BYTES
                ..2 * registers::DIRECT_MEMORY_ACCESS_REGISTER_PAGE_OFFSET_BYTES)
                .contains(&offset),
            "a channel register access off the DMA page: {offset:#x}"
        );
    }
}

impl Hardware for Channel {
    fn read(&mut self, offset: u32) -> u32 {
        Channel::assert_on_the_page(offset);
        self.shared.borrow_mut().read(offset)
    }
    fn write(&mut self, offset: u32, value: u32) {
        Channel::assert_on_the_page(offset);
        self.shared.borrow_mut().write(offset, value);
    }
    /// Takes no time, and counts what it was asked for: a data plane that waits a simulated
    /// second in all is waiting without end, and the test fails rather than hangs.
    fn delay_microseconds(&mut self, microseconds: u64) {
        let mut shared = self.shared.borrow_mut();
        shared.channel_delayed_microseconds += microseconds;
        assert!(
            shared.channel_delayed_microseconds < 1_000_000,
            "a data plane waited a simulated second on the channel"
        );
    }
}

impl Tails for Channel {
    fn set_receive_tail(&mut self, tail_pointer_low_bits: u32) {
        self.write(
            registers::CHANNEL_RECEIVE_DESCRIPTOR_TAIL_POINTER_REGISTER,
            tail_pointer_low_bits,
        );
    }
    fn set_transmit_tail(&mut self, tail_pointer_low_bits: u32) {
        self.write(
            registers::CHANNEL_TRANSMIT_DESCRIPTOR_TAIL_POINTER_REGISTER,
            tail_pointer_low_bits,
        );
    }
    fn barrier(&mut self) {
        // A fence orders; it cleans and invalidates nothing. On a non-coherent machine it is not
        // enough, which is the point of modeling one.
        self.shared.borrow_mut().barriers += 1;
    }
}

/// A `YT8531` on the MDIO bus: clause 22 registers, the extended-register window, and a link.
pub(crate) struct PhysicalLayerDevice {
    registers: [u16; 32],
    extended: BTreeMap<u16, u16>,
    link: Option<Link>,
}

impl PhysicalLayerDevice {
    /// A `YT8531` strapped to 1.8 V I/O, with every bit this driver clears set, so a test sees
    /// each one cleared.
    pub(crate) fn yt8531_at_1800_millivolts() -> PhysicalLayerDevice {
        let mut registers = [0; 32];
        registers[management_data_io::PHYSICAL_LAYER_DEVICE_ID_1_REGISTER as usize] =
            (motorcomm_physical_layer_device::MOTORCOMM_YT8531_PHYSICAL_LAYER_DEVICE_ID >> 16)
                as u16;
        registers[management_data_io::PHYSICAL_LAYER_DEVICE_ID_2_REGISTER as usize] =
            motorcomm_physical_layer_device::MOTORCOMM_YT8531_PHYSICAL_LAYER_DEVICE_ID as u16;
        let mut extended = BTreeMap::new();
        extended.insert(
            motorcomm_physical_layer_device::EXTENDED_CHIP_CONFIGURATION_REGISTER,
            0x2 << 4 | motorcomm_physical_layer_device::RECEIVE_CLOCK_DELAY_ENABLE,
        );
        extended.insert(
            motorcomm_physical_layer_device::EXTENDED_SYNCHRONOUS_ETHERNET_CONFIGURATION_REGISTER,
            motorcomm_physical_layer_device::SYNCHRONOUS_ETHERNET_CLOCK_OUTPUT_ENABLE,
        );
        extended.insert(
            motorcomm_physical_layer_device::MOTORCOMM_EXTENDED_SLEEP_CONTROL_1_REGISTER,
            motorcomm_physical_layer_device::SLEEP_CONTROL_1_SLEEP_MODE_ENABLE | 1 << 14,
        );
        extended.insert(
            motorcomm_physical_layer_device::MOTORCOMM_EXTENDED_CLOCK_GATING_REGISTER,
            motorcomm_physical_layer_device::CLOCK_GATING_RECEIVE_CLOCK_ENABLE,
        );
        extended.insert(
            motorcomm_physical_layer_device::EXTENDED_PAD_DRIVE_STRENGTH_REGISTER,
            0xffff,
        );
        registers[management_data_io::BASIC_MODE_CONTROL_REGISTER as usize] =
            management_data_io::BASIC_MODE_CONTROL_AUTONEGOTIATION_ENABLE;
        PhysicalLayerDevice {
            registers,
            extended,
            link: None,
        }
    }
    /// Set a clause 22 register directly.
    pub(crate) fn write_raw(&mut self, register: u8, value: u16) {
        self.registers[register as usize] = value;
    }
    /// Read a clause 22 register directly.
    pub(crate) fn raw(&self, register: u8) -> u16 {
        self.registers[register as usize]
    }
    /// An extended register's value.
    pub(crate) fn extended(&self, bus_address: u16) -> u16 {
        self.extended.get(&bus_address).copied().unwrap_or(0)
    }
    /// Plug a cable in, or pull it out.
    pub(crate) fn set_link(&mut self, link: Option<Link>) {
        self.link = link;
    }
}

impl ManagementDataIo for PhysicalLayerDevice {
    fn read(
        &mut self,
        _physical_layer_device_bus_address: u8,
        register: u8,
    ) -> Result<u16, management_data_io::Error> {
        let register = register & 0x1f;
        Ok(match register {
            motorcomm_physical_layer_device::EXTENDED_REGISTER_DATA_PORT => self.extended(
                self.registers
                    [motorcomm_physical_layer_device::EXTENDED_REGISTER_BUS_ADDRESS_PORT as usize],
            ),
            management_data_io::BASIC_MODE_STATUS_REGISTER => {
                if self.link.is_some() {
                    management_data_io::BASIC_MODE_STATUS_LINK_STATUS
                        | management_data_io::BASIC_MODE_STATUS_AUTONEGOTIATION_COMPLETE
                } else {
                    0
                }
            }
            management_data_io::AUTONEGOTIATION_ADVERTISEMENT_REGISTER => {
                management_data_io::AUTONEGOTIATION_LINK_PARTNER_100BASE_TWISTED_PAIR_FULL_DUPLEX
                    | management_data_io::AUTONEGOTIATION_LINK_PARTNER_100BASE_TWISTED_PAIR
                    | management_data_io::AUTONEGOTIATION_LINK_PARTNER_10BASE_T_FULL_DUPLEX
                    | management_data_io::AUTONEGOTIATION_LINK_PARTNER_10BASE_T
            }
            management_data_io::AUTONEGOTIATION_LINK_PARTNER_ABILITIES_REGISTER => {
                self.link.map_or(0, |l| match l.speed {
                    LinkSpeed::OneGigabitPerSecond => 0,
                    LinkSpeed::HundredMegabitsPerSecond if l.full_duplex => {
                        management_data_io::AUTONEGOTIATION_LINK_PARTNER_100BASE_TWISTED_PAIR_FULL_DUPLEX
                    }
                    LinkSpeed::HundredMegabitsPerSecond => management_data_io::AUTONEGOTIATION_LINK_PARTNER_100BASE_TWISTED_PAIR,
                    LinkSpeed::TenMegabitsPerSecond if l.full_duplex => {
                        management_data_io::AUTONEGOTIATION_LINK_PARTNER_10BASE_T_FULL_DUPLEX
                    }
                    LinkSpeed::TenMegabitsPerSecond => management_data_io::AUTONEGOTIATION_LINK_PARTNER_10BASE_T,
                })
            }
            management_data_io::CONTROL_1000BASE_T_REGISTER => {
                management_data_io::CONTROL_1000BASE_T_ADVERTISE_FULL_DUPLEX
                    | management_data_io::CONTROL_1000BASE_T_ADVERTISE_HALF_DUPLEX
            }
            management_data_io::STATUS_1000BASE_T_REGISTER => match self.link {
                Some(Link {
                    speed: LinkSpeed::OneGigabitPerSecond,
                    full_duplex: true,
                }) => management_data_io::STATUS_1000BASE_T_LINK_PARTNER_FULL_DUPLEX_CAPABLE,
                Some(Link {
                    speed: LinkSpeed::OneGigabitPerSecond,
                    full_duplex: false,
                }) => management_data_io::STATUS_1000BASE_T_LINK_PARTNER_HALF_DUPLEX_CAPABLE,
                _ => 0,
            },
            r => self.registers[r as usize],
        })
    }
    fn write(
        &mut self,
        _physical_layer_device_bus_address: u8,
        register: u8,
        value: u16,
    ) -> Result<(), management_data_io::Error> {
        let register = register & 0x1f;
        match register {
            motorcomm_physical_layer_device::EXTENDED_REGISTER_DATA_PORT => {
                self.extended.insert(
                    self.registers
                        [motorcomm_physical_layer_device::EXTENDED_REGISTER_BUS_ADDRESS_PORT
                            as usize],
                    value,
                );
            }
            management_data_io::BASIC_MODE_CONTROL_REGISTER => {
                self.registers[0] = value
                    & !(management_data_io::BASIC_MODE_CONTROL_AUTONEGOTIATION_RESTART
                        | management_data_io::BASIC_MODE_CONTROL_RESET);
            }
            r => self.registers[r as usize] = value,
        }
        Ok(())
    }
}

/// The controller.
pub(crate) struct NetworkInterfaceController {
    shared: Rc<RefCell<Shared>>,
    memory: Rc<Memory>,
    /// The physical layer device behind the MDIO pair.
    pub physical_layer_device: PhysicalLayerDevice,
    reset_polls: u32,
    reset_left: Option<u32>,
    receive_clock: bool,
    flush_wedged: bool,
    loopback_broken: bool,
    wire: Vec<Vec<u8>>,
    /// The microseconds every delay so far has asked for: the simulation's clock.
    clock_microseconds: u64,
    /// A step back the clock takes at one reading: how many readings until it, and how far.
    clock_step_back: Option<(u32, u64)>,
    /// The microseconds and the number of delays asked for since the controller was made, which
    /// [`DELAY_BOUND_MICROSECONDS`] and [`DELAY_BOUND_CALLS`] bound.
    delayed: (u64, u64),
}

/// More simulated time than any wait in the crate takes, the link wait's five seconds included:
/// a poll loop that runs past it never ends, and the simulator says so rather than hanging the
/// test.
const DELAY_BOUND_MICROSECONDS: u64 = 60_000_000;
/// More delays than any wait in the crate asks for, the probe's one-microsecond polls included,
/// for a loop whose delays are too short to reach [`DELAY_BOUND_MICROSECONDS`] quickly.
const DELAY_BOUND_CALLS: u64 = 1_000_000;

const VERSION: u32 = 0x1052;
/// 40-bit addressing, 2 KiB queue memories each way.
const HARDWARE_FEATURE_1: u32 = 1 << 14 | 4 << 6 | 4;

impl NetworkInterfaceController {
    /// A controller fresh out of reset over `memory`. `_region` is where the tests will put the
    /// rings; the controller learns it from the base registers like the real one.
    pub(crate) fn new(_region: u64, memory: Memory) -> NetworkInterfaceController {
        let mut network_interface_controller = NetworkInterfaceController {
            shared: Rc::new(RefCell::new(Shared::default())),
            memory: Rc::new(memory),
            physical_layer_device: PhysicalLayerDevice::yt8531_at_1800_millivolts(),
            reset_polls: 1,
            reset_left: None,
            receive_clock: true,
            flush_wedged: false,
            loopback_broken: false,
            wire: Vec::new(),
            clock_microseconds: 0,
            clock_step_back: None,
            delayed: (0, 0),
        };
        network_interface_controller.reset_registers();
        network_interface_controller
    }

    fn reset_registers(&mut self) {
        let mut shared = self.shared.borrow_mut();
        shared.registers.clear();
        shared
            .registers
            .insert(registers::CORE_VERSION_REGISTER, VERSION);
        shared.registers.insert(
            registers::mac_hardware_feature_register(1),
            HARDWARE_FEATURE_1,
        );
        shared
            .registers
            .insert(registers::MAC_ADDRESS_0_HIGH_REGISTER, 0xffff);
        shared
            .registers
            .insert(registers::MAC_ADDRESS_0_LOW_REGISTER, 0xffff_ffff);
        shared.receive_cursor = 0;
        shared.transmit_cursor = 0;
    }

    /// How many reads of the bus mode register the software reset takes to clear.
    pub(crate) fn set_reset_polls(&mut self, n: u32) {
        self.reset_polls = n;
    }
    /// The physical layer device stops driving the receive clock, and the software reset never completes.
    pub(crate) fn stop_receive_clock(&mut self) {
        self.receive_clock = false;
    }
    /// The transmit queue flush never completes.
    pub(crate) fn wedge_transmit_flush(&mut self) {
        self.flush_wedged = true;
    }
    /// The MAC's loopback does nothing.
    pub(crate) fn break_loopback(&mut self) {
        self.loopback_broken = true;
    }
    /// Set a register as a hardware fault would leave it, for a test of what the bring-up does
    /// with a value it should refuse.
    #[cfg(test)]
    pub(crate) fn set_register(&mut self, offset: u32, value: u32) {
        self.shared.borrow_mut().registers.insert(offset, value);
    }
    /// Clearing a channel's start bit no longer stops it: it never reports itself stopped.
    #[cfg(test)]
    pub(crate) fn ignore_stops(&mut self) {
        self.shared.borrow_mut().ignores_stop = true;
    }
    /// A channel told to stop reports itself stopped only after `reads` reads of the status
    /// register, as a channel finishing a descriptor would.
    #[cfg(test)]
    pub(crate) fn set_stop_reads(&mut self, reads: u32) {
        self.shared.borrow_mut().stop_reads = reads;
    }
    /// Start the clock at `microseconds`, as a machine that has been up a while would, so a test
    /// can tell an elapsed time from a clock reading.
    #[cfg(test)]
    pub(crate) fn set_clock_microseconds(&mut self, microseconds: u64) {
        self.clock_microseconds = microseconds;
    }
    /// After `readings` more readings, the clock steps back `microseconds`, as a caller's clock
    /// that is not monotonic might, so a test can show no wait trusts it.
    #[cfg(test)]
    pub(crate) fn step_clock_back(&mut self, readings: u32, microseconds: u64) {
        self.clock_step_back = Some((readings, microseconds));
    }
    /// How many handles on the region are alive, this controller's own included: one more than
    /// the controller's means someone still holds the region, or leaked it.
    #[cfg(test)]
    pub(crate) fn region_handles(&self) -> usize {
        Rc::strong_count(&self.memory)
    }
    /// Take back the handles that a data plane leaked on purpose when a stop failed, so that
    /// Miri's leak check sees a test that exercises that path as finished with them. `regions` and
    /// `channels` are how many handles on the region and on the register page are leaked and
    /// never to be used again; the function checks that exactly that many exist beyond the
    /// controller's own, so a handle still in use is refused with a panic, not freed.
    #[cfg(miri)]
    #[allow(unsafe_code)]
    pub(crate) fn release_leaked_handles(&self, regions: usize, channels: usize) {
        assert_eq!(Rc::strong_count(&self.memory), 1 + regions);
        assert_eq!(Rc::strong_count(&self.shared), 1 + channels);
        // SAFETY: each pointer comes from an `Rc` this controller holds, and each decrement
        // undoes one count that a forgotten handle took and can never give back. The checks
        // above leave the controller's own count in place, so nothing is freed here.
        unsafe {
            for _ in 0..regions {
                Rc::decrement_strong_count(Rc::as_ptr(&self.memory));
            }
            for _ in 0..channels {
                Rc::decrement_strong_count(Rc::as_ptr(&self.shared));
            }
        }
    }
    /// A register's current value.
    pub(crate) fn register(&self, offset: u32) -> u32 {
        self.shared.borrow().register(offset)
    }
    fn set(&self, offset: u32, value: u32) {
        self.shared.borrow_mut().registers.insert(offset, value);
    }
    fn receive_cursor(&self) -> u16 {
        self.shared.borrow().receive_cursor
    }
    fn transmit_cursor(&self) -> u16 {
        self.shared.borrow().transmit_cursor
    }
    /// The receive tail register.
    pub(crate) fn receive_tail(&self) -> u32 {
        self.register(registers::CHANNEL_RECEIVE_DESCRIPTOR_TAIL_POINTER_REGISTER)
    }
    /// How many barriers the data plane has taken.
    pub(crate) fn barriers(&self) -> usize {
        self.shared.borrow().barriers
    }
    /// The frames the controller put on the wire, CRC not included.
    pub(crate) fn wire_out(&self) -> Vec<Vec<u8>> {
        self.wire.clone()
    }

    /// The CPU's handle on the region, as a data plane owns it.
    pub(crate) fn region(&self) -> Cpu {
        Cpu(Rc::clone(&self.memory))
    }

    /// A handle on the DMA register page, as a data plane owns it.
    pub(crate) fn channel(&self) -> Channel {
        Channel {
            shared: Rc::clone(&self.shared),
        }
    }

    /// Run `f` with the CPU's handle on the region and a handle on the DMA register page.
    pub fn with<R>(&mut self, f: impl FnOnce(&mut Cpu, &mut Channel) -> R) -> R {
        f(&mut self.region(), &mut self.channel())
    }

    /// Configure the controller over rings in its memory and start it at 1000 Mbit/s, as the
    /// kernel half does before handing the data plane over.
    pub(crate) fn program_rings_and_start(&mut self) {
        self.program_rings();
        controller::start(
            self,
            Link {
                speed: LinkSpeed::OneGigabitPerSecond,
                full_duplex: true,
            },
            false,
        );
    }

    /// Configure the controller over rings in its memory and leave it stopped.
    pub(crate) fn program_rings(&mut self) {
        self.program_rings_of::<{ crate::RECEIVE_ENTRIES }, { crate::TRANSMIT_ENTRIES }>();
    }

    /// Configure the controller over rings of the given sizes in its memory and start it at
    /// 1000 Mbit/s.
    pub(crate) fn program_rings_of_and_start<
        const RECEIVE_RING_ENTRIES: u16,
        const TRANSMIT_RING_ENTRIES: u16,
    >(
        &mut self,
    ) {
        self.program_rings_of::<RECEIVE_RING_ENTRIES, TRANSMIT_RING_ENTRIES>();
        controller::start(
            self,
            Link {
                speed: LinkSpeed::OneGigabitPerSecond,
                full_duplex: true,
            },
            false,
        );
    }

    /// Configure the controller over rings of the given sizes in its memory and leave it stopped.
    pub(crate) fn program_rings_of<
        const RECEIVE_RING_ENTRIES: u16,
        const TRANSMIT_RING_ENTRIES: u16,
    >(
        &mut self,
    ) {
        let id = Identity::read(self);
        let region = self.region();
        controller::configure_with_ring_entries::<RECEIVE_RING_ENTRIES, TRANSMIT_RING_ENTRIES>(
            self,
            &id,
            &BUS_CONFIGURATION,
            &region,
            crate::StationMacAddress::new([0x6c, 0xcf, 0x39, 0, 0x47, 0x2c]).unwrap(),
        )
        .unwrap();
    }

    fn ring(&self, base: u32, base_high: u32, length: u32) -> (u64, u16) {
        let b = u64::from(self.register(base_high)) << 32 | u64::from(self.register(base));
        (b, (self.register(length) + 1) as u16)
    }

    fn index_of_tail(&self, base: u64, tail: u32, n: u16) -> u16 {
        ((u64::from(tail).wrapping_sub(base & 0xffff_ffff) / 16) % u64::from(n)) as u16
    }

    fn descriptor(&self, physical_address: u64) -> [u32; 4] {
        let mut b = [0u8; 16];
        self.memory.device_read(physical_address, &mut b);
        let w = |i: usize| u32::from_le_bytes(b[4 * i..4 * i + 4].try_into().unwrap());
        [w(0), w(1), w(2), w(3)]
    }

    fn set_descriptor(&self, physical_address: u64, d: [u32; 4]) {
        let mut b = [0u8; 16];
        for (i, w) in d.iter().enumerate() {
            b[4 * i..4 * i + 4].copy_from_slice(&w.to_le_bytes());
        }
        self.memory.device_write(physical_address, &b);
    }

    fn status(&mut self, bit: u32) {
        *self
            .shared
            .borrow_mut()
            .registers
            .entry(registers::CHANNEL_STATUS_REGISTER)
            .or_insert(0) |= bit;
    }

    /// How many receive descriptors the device could fill right now.
    pub(crate) fn receive_available(&self) -> usize {
        let (base, n) = self.ring(
            registers::CHANNEL_RECEIVE_DESCRIPTOR_LIST_BASE_PHYSICAL_ADDRESS_LOW_REGISTER,
            registers::CHANNEL_RECEIVE_DESCRIPTOR_LIST_BASE_PHYSICAL_ADDRESS_HIGH_REGISTER,
            registers::CHANNEL_RECEIVE_DESCRIPTOR_RING_LENGTH_IN_DESCRIPTORS_REGISTER,
        );
        let tail = self.index_of_tail(base, self.receive_tail(), n);
        let mut i = self.receive_cursor();
        let mut count = 0;
        while i != tail
            && self.descriptor(base + u64::from(i) * 16)[3]
                & RECEIVE_DESCRIPTOR_WORD_3_OWNED_BY_DEVICE
                != 0
        {
            count += 1;
            i = (i + 1) % n;
        }
        count
    }

    fn is_receiving(&self) -> bool {
        self.register(registers::CHANNEL_RECEIVE_CONTROL_REGISTER)
            & registers::CHANNEL_RECEIVE_CONTROL_START_RECEIVE
            != 0
            && self.register(registers::MAC_CONFIGURATION_REGISTER)
                & registers::MAC_CONFIGURATION_RECEIVER_ENABLE
                != 0
    }

    /// Deliver `wire` (frame and CRC) into the next receive descriptor, if the device owns one.
    fn deliver(&mut self, wire: &[u8], error: bool) -> bool {
        if !self.is_receiving() {
            return false;
        }
        let (base, n) = self.ring(
            registers::CHANNEL_RECEIVE_DESCRIPTOR_LIST_BASE_PHYSICAL_ADDRESS_LOW_REGISTER,
            registers::CHANNEL_RECEIVE_DESCRIPTOR_LIST_BASE_PHYSICAL_ADDRESS_HIGH_REGISTER,
            registers::CHANNEL_RECEIVE_DESCRIPTOR_RING_LENGTH_IN_DESCRIPTORS_REGISTER,
        );
        let tail = self.index_of_tail(base, self.receive_tail(), n);
        let cursor = self.receive_cursor();
        let at = base + u64::from(cursor) * 16;
        if cursor == tail || self.descriptor(at)[3] & RECEIVE_DESCRIPTOR_WORD_3_OWNED_BY_DEVICE == 0
        {
            self.status(registers::CHANNEL_STATUS_RECEIVE_BUFFER_UNAVAILABLE);
            return false;
        }
        let d = self.descriptor(at);
        let buffer = u64::from(d[1]) << 32 | u64::from(d[0]);
        self.memory.device_write(buffer, wire);
        let error_summary = if error {
            RECEIVE_DESCRIPTOR_WORD_3_ERROR_SUMMARY
        } else {
            0
        };
        self.set_descriptor(
            at,
            [
                0,
                0,
                0,
                RECEIVE_DESCRIPTOR_WORD_3_FIRST_DESCRIPTOR
                    | RECEIVE_DESCRIPTOR_WORD_3_LAST_DESCRIPTOR
                    | error_summary
                    | wire.len() as u32,
            ],
        );
        self.status(registers::CHANNEL_STATUS_RECEIVE_INTERRUPT);
        self.shared.borrow_mut().receive_cursor = (cursor + 1) % n;
        true
    }

    /// A frame arrives off the wire (the simulation appends a CRC). True when it was delivered.
    pub(crate) fn wire_in(&mut self, frame: &[u8]) -> bool {
        let mut w = frame.to_vec();
        w.extend_from_slice(&[0xc0, 0xff, 0xee, 0x00]);
        self.deliver(&w, false)
    }

    /// A frame arrives with a receive error.
    pub(crate) fn wire_in_with_error(&mut self, frame: &[u8]) -> bool {
        let mut w = frame.to_vec();
        w.extend_from_slice(&[0; 4]);
        self.deliver(&w, true)
    }

    /// Run the transmit DMA until it suspends.
    pub(crate) fn step(&mut self) {
        if self.register(registers::CHANNEL_TRANSMIT_CONTROL_REGISTER)
            & registers::CHANNEL_TRANSMIT_CONTROL_START_TRANSMISSION
            == 0
        {
            return;
        }
        let (base, n) = self.ring(
            registers::CHANNEL_TRANSMIT_DESCRIPTOR_LIST_BASE_PHYSICAL_ADDRESS_LOW_REGISTER,
            registers::CHANNEL_TRANSMIT_DESCRIPTOR_LIST_BASE_PHYSICAL_ADDRESS_HIGH_REGISTER,
            registers::CHANNEL_TRANSMIT_DESCRIPTOR_RING_LENGTH_IN_DESCRIPTORS_REGISTER,
        );
        loop {
            let tail = self.index_of_tail(
                base,
                self.register(registers::CHANNEL_TRANSMIT_DESCRIPTOR_TAIL_POINTER_REGISTER),
                n,
            );
            let cursor = self.transmit_cursor();
            if cursor == tail {
                return;
            }
            let at = base + u64::from(cursor) * 16;
            let d = self.descriptor(at);
            if d[3] & TRANSMIT_DESCRIPTOR_WORD_3_OWNED_BY_DEVICE == 0 {
                self.status(registers::CHANNEL_STATUS_TRANSMIT_BUFFER_UNAVAILABLE);
                return;
            }
            let buffer = u64::from(d[1]) << 32 | u64::from(d[0]);
            let mut frame =
                vec![0u8; (d[2] & TRANSMIT_DESCRIPTOR_WORD_2_BUFFER_1_LENGTH_BYTES_MASK) as usize];
            self.memory.device_read(buffer, &mut frame);
            self.set_descriptor(
                at,
                [0, 0, 0, d[3] & !TRANSMIT_DESCRIPTOR_WORD_3_OWNED_BY_DEVICE],
            );
            if d[2] & TRANSMIT_DESCRIPTOR_WORD_2_INTERRUPT_ON_COMPLETION != 0 {
                self.status(registers::CHANNEL_STATUS_TRANSMIT_INTERRUPT);
            }
            self.shared.borrow_mut().transmit_cursor = (cursor + 1) % n;
            let configuration = self.register(registers::MAC_CONFIGURATION_REGISTER);
            if configuration & registers::MAC_CONFIGURATION_LOOPBACK_MODE != 0 {
                if !self.loopback_broken {
                    let mut w = frame.clone();
                    w.extend_from_slice(&[0xc0, 0xff, 0xee, 0x00]);
                    self.deliver(&w, false);
                }
            } else if configuration & registers::MAC_CONFIGURATION_TRANSMITTER_ENABLE != 0 {
                self.wire.push(frame);
            }
        }
    }
}

impl NetworkInterfaceController {
    /// What the simulated clock advances for a delay of `microseconds`. Under Miri a delay of one
    /// microsecond advances it by 100, as a coarse clock does (see [`crate::bring_up::Port`]): a
    /// wait that polls once a microsecond for a tenth of a second costs a thousand looks, not a
    /// hundred thousand, which Miri takes most of an hour to interpret. The probe wait still ends on
    /// the same bound and its elapsed time still divides evenly by the step; the transmit flush
    /// wait counts its calls, so it takes 100 times the simulated time and saves nothing.
    #[cfg(miri)]
    fn elapsed_by_delay(microseconds: u64) -> u64 {
        if microseconds <= 1 { 100 } else { microseconds }
    }
    #[cfg(not(miri))]
    fn elapsed_by_delay(microseconds: u64) -> u64 {
        microseconds.max(1)
    }
}

impl Hardware for NetworkInterfaceController {
    fn read(&mut self, offset: u32) -> u32 {
        match offset {
            registers::DIRECT_MEMORY_ACCESS_BUS_MODE_REGISTER => {
                if let Some(left) = self.reset_left {
                    if self.receive_clock && left <= 1 {
                        self.reset_left = None;
                        let v = self.register(offset)
                            & !registers::DIRECT_MEMORY_ACCESS_BUS_MODE_SOFTWARE_RESET;
                        self.set(offset, v);
                    } else if self.receive_clock {
                        self.reset_left = Some(left - 1);
                    }
                }
                self.register(offset)
            }
            registers::TRANSMIT_QUEUE_0_OPERATION_MODE_REGISTER if !self.flush_wedged => {
                let v = self.register(offset) & !registers::TRANSMIT_QUEUE_0_OPERATION_MODE_FLUSH;
                self.set(offset, v);
                v
            }
            _ => self.shared.borrow_mut().read(offset),
        }
    }

    fn write(&mut self, offset: u32, value: u32) {
        match offset {
            registers::DIRECT_MEMORY_ACCESS_BUS_MODE_REGISTER
                if value & registers::DIRECT_MEMORY_ACCESS_BUS_MODE_SOFTWARE_RESET != 0 =>
            {
                self.reset_registers();
                self.set(offset, value);
                self.reset_left = Some(self.reset_polls);
            }
            registers::MAC_MANAGEMENT_DATA_IO_BUS_ADDRESS_REGISTER
                if value & management_data_io::COMMAND_BUSY != 0 =>
            {
                let physical_layer_device = ((value
                    >> management_data_io::PHYSICAL_LAYER_DEVICE_BUS_ADDRESS_SHIFT)
                    & 0x1f) as u8;
                let register =
                    ((value >> management_data_io::REGISTER_BUS_ADDRESS_SHIFT) & 0x1f) as u8;
                if value & (0x3 << 2) == management_data_io::OPERATION_COMMAND_READ {
                    let r = self
                        .physical_layer_device
                        .read(physical_layer_device, register)
                        .unwrap();
                    self.set(
                        registers::MAC_MANAGEMENT_DATA_IO_DATA_REGISTER,
                        u32::from(r),
                    );
                } else {
                    let data =
                        self.register(registers::MAC_MANAGEMENT_DATA_IO_DATA_REGISTER) as u16;
                    self.physical_layer_device
                        .write(physical_layer_device, register, data)
                        .unwrap();
                }
                self.set(offset, value & !management_data_io::COMMAND_BUSY);
            }
            _ => {
                self.shared.borrow_mut().write(offset, value);
            }
        }
    }

    fn delay_microseconds(&mut self, microseconds: u64) {
        let elapsed = Self::elapsed_by_delay(microseconds);
        self.clock_microseconds += elapsed;
        self.delayed.0 += elapsed;
        self.delayed.1 += 1;
        assert!(
            self.delayed.0 <= DELAY_BOUND_MICROSECONDS && self.delayed.1 <= DELAY_BOUND_CALLS,
            "a wait never ended: {} microseconds over {} delays",
            self.delayed.0,
            self.delayed.1
        );
        self.step();
    }
}

// SAFETY: the memory is `REGION_BYTES` long (see `Memory::new`), and the `DirectMemoryAccessRegion`
// promises above hold for all of it.
#[allow(unsafe_code)]
unsafe impl SizedDirectMemoryAccessRegion for Cpu {
    /// Large enough for rings of any size, so one simulator serves every layout.
    const REGION_BYTES: u64 = layout::DirectMemoryAccessRegionLayout::<
        { layout::MAXIMUM_RING_ENTRIES },
        { layout::MAXIMUM_RING_ENTRIES },
    >::DIRECT_MEMORY_ACCESS_REGION_BYTES;
}

// SAFETY: the one region this port lends is its `Cpu`, which holds `Cpu::REGION_BYTES`.
#[allow(unsafe_code)]
unsafe impl SizedDirectMemoryAccessRegion for NetworkInterfaceController {
    const REGION_BYTES: u64 = Cpu::REGION_BYTES;
}

impl crate::bring_up::Port for NetworkInterfaceController {
    type Region<'a> = Cpu;
    type Tails<'a> = Channel;
    fn with_region<R>(&mut self, f: impl FnOnce(&mut Cpu, &mut Channel) -> R) -> R {
        self.with(f)
    }
    fn now_microseconds(&mut self) -> u64 {
        if let Some((readings, microseconds)) = self.clock_step_back {
            if readings == 0 {
                self.clock_microseconds -= microseconds;
                self.clock_step_back = None;
            } else {
                self.clock_step_back = Some((readings - 1, microseconds));
            }
        }
        self.clock_microseconds
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn management_data_io_through_the_controller_reaches_the_physical_layer_device() {
        let mut network_interface_controller =
            NetworkInterfaceController::new(0, Memory::coherent(0));
        let id = management_data_io::physical_layer_device_id(
            &mut management_data_io::Bus::new(&mut network_interface_controller),
            0,
        )
        .unwrap();
        assert_eq!(
            id,
            motorcomm_physical_layer_device::MOTORCOMM_YT8531_PHYSICAL_LAYER_DEVICE_ID
        );
    }

    #[test]
    fn an_unsnooped_write_back_cache_hides_the_cpus_stores_from_the_device() {
        let m = Rc::new(Memory::write_back_unsnooped(0x1000));
        Cpu(Rc::clone(&m)).write_u64(0, 0x1122_3344_5566_7788);
        let mut b = [0; 8];
        m.device_read(0x1000, &mut b);
        assert_eq!(b, [0; 8]);
        assert_eq!(Cpu(m).read_u64(0), 0x1122_3344_5566_7788);
    }

    #[test]
    fn an_unsnooped_write_through_cache_hides_the_devices_stores_from_the_cpu() {
        let m = Rc::new(Memory::write_through_unsnooped(0x1000));
        Cpu(Rc::clone(&m)).write_u64(0, 1);
        m.device_write(0x1000, &[9; 8]);
        assert_eq!(Cpu(m).read_u64(0), 1);
    }
}
