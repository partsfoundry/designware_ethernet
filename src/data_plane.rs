//! **The data plane**: the region and channel a driver supplies, and the receive and transmit loop
//! over them.

use super::*;

/// **The DMA region, as the data plane reads and writes it, and where the device sees it.** A
/// network-stack half implements it over its mapping of the region, a kernel half over the same
/// region during the bring-up's coherence probe; the host tests implement it over a simulated
/// memory. `e1000e`'s `DirectMemoryAccessRegion`, with the same shape and the same contract.
///
/// The trait is `unsafe` because the device reaches the memory behind the compiler's back, at the
/// address [`DirectMemoryAccessRegion::bus_address`] reports: a wrong address, or memory released
/// while the device still holds it, lets the device write memory Rust has given to something
/// else. Its implementation is the one `unsafe` a caller writes; every call into the crate is safe.
///
/// What the crate guarantees: offsets are bytes from the region's base. Every access lies inside
/// [`layout::DIRECT_MEMORY_ACCESS_REGION_BYTES`]: the Kani harnesses prove each descriptor and
/// buffer offset inside its part of the region and each delivered frame inside its buffer. Every
/// [`DirectMemoryAccessRegion::read_u64`] and [`DirectMemoryAccessRegion::write_u64`] offset is a
/// multiple of 8. An implementation may still bound them (a mapped window, for example, that
/// panics on an out-of-window offset rather than touching memory it was not given). A
/// [`DataPlane`] that owns the region stops the device's DMA before it gives the region up
/// ([`DataPlane`]'s section on dropping).
///
/// What may be assumed: device DMA is coherent with the CPU's caches, so an implementation does no
/// cache maintenance. The bring-up measures it rather than assume it:
/// [`cache_coherence`](crate::cache_coherence) runs once per bring-up, and a machine whose device
/// DMA is not coherent is refused
/// ([`bring_up::Error::NotCoherent`](crate::bring_up::Error::NotCoherent)) before any frame
/// moves.
///
/// # Safety
///
/// An implementation promises, for every value of the type, for as long as the value lives:
///
/// 1. **The reported bus address is where the device sees this memory.** For every offset below
///    [`layout::DIRECT_MEMORY_ACCESS_REGION_BYTES`], the controller's DMA reading or writing bus
///    address `bus_address() + offset` reaches the byte the methods reach at `offset`.
///    [`DirectMemoryAccessRegion::bus_address`] answers the same on every call.
/// 2. **The memory is valid for the region's length**:
///    [`layout::DIRECT_MEMORY_ACCESS_REGION_BYTES`] bytes, readable and writable through the
///    methods, and contiguous as the device sees it.
/// 3. **No one else accesses the memory except through this trait.** Nothing but this trait's
///    methods and the controller's DMA reads or writes it: no reference to it is held elsewhere,
///    and no other mapping of it is used except through another value of a type that keeps these
///    promises.
/// 4. **It stays mapped for as long as the value lives.** Dropping the value may release the
///    memory; nothing before that may.
/// 5. **Every method is a volatile access** (`core::ptr::read_volatile` and `write_volatile`, or a
///    copy built from them): a read is never served from an earlier one, and a write is never
///    dropped or merged, because the device writes the memory and reads what the driver writes
///    without the compiler seeing either. `&self` on the reads is a borrow of the mapping, not a
///    promise that the memory does not change. Ordering against the device is
///    [`Tails::barrier`]'s.
///
/// An implementation over ordinary memory with a made-up address, as the README's example is,
/// keeps the promises only because nothing at that address is a device.
#[allow(unsafe_code)]
pub unsafe trait DirectMemoryAccessRegion {
    /// Where the device sees byte 0 of the region: the address descriptors name and the ring base
    /// registers hold.
    fn bus_address(&self) -> u64;
    /// Read the little-endian `u64` at `offset`, as one volatile 64-bit load.
    fn read_u64(&self, offset: u64) -> u64;
    /// Write `value` at `offset`, little-endian, as one volatile 64-bit store.
    fn write_u64(&mut self, offset: u64, value: u64);
    /// Copy `out.len()` bytes starting at `offset` into `out`, by volatile loads.
    fn read_bytes(&self, offset: u64, out: &mut [u8]);
    /// Copy `source` to `offset`, by volatile stores.
    fn write_bytes(&mut self, offset: u64, source: &[u8]);
}

/// **The two tail pointer registers, and the ordering between them and the region.** Whoever
/// holds the controller's DMA register page
/// ([`registers::DIRECT_MEMORY_ACCESS_REGISTER_PAGE_OFFSET_BYTES`]) implements it: a network-stack
/// half over its mapping of that one page, beside the [`Hardware`] a [`DataPlane`] starts and
/// stops the channel with, and a kernel half over its mapping of the window during the bring-up;
/// the host tests implement it over the simulator's registers.
///
/// What an implementation guarantees: each tail write is one volatile 32-bit store to channel 0's
/// register, [`registers::CHANNEL_RECEIVE_DESCRIPTOR_TAIL_POINTER_REGISTER`] or
/// [`registers::CHANNEL_TRANSMIT_DESCRIPTOR_TAIL_POINTER_REGISTER`]. A tail write is what tells a
/// suspended DMA channel that descriptors are waiting, so none may be dropped, merged or held back
/// to a later store.
///
/// What the crate guarantees: a value is the low 32 bits of the physical address one past the last
/// descriptor the device may use. Configuring the controller refuses a region straddling a 4 GiB
/// boundary
/// ([`network_interface_controller::Error::RegionOutOfReach`](crate::network_interface_controller::Error::RegionOutOfReach)),
/// so the high bits the controller holds from the ring's base are the same for every value.
///
/// [`Tails::barrier`] orders the region against the device on every architecture the crate builds
/// for: on `x86_64` a compiler fence (`core::sync::atomic::compiler_fence`) is enough, since the
/// processor keeps stores in order and loads in order; on `aarch64` it is `dmb osh` (Linux's
/// `dma_wmb` and `dma_rmb` are its store and load halves, `dmb oshst` and `dmb oshld`); on
/// `riscv64`, the JH7110's architecture, it is `fence iorw, iorw` (Linux orders a store before a
/// register write with `fence w, o` and two loads with `fence r, r`).
pub trait Tails {
    /// Write the receive tail pointer's low 32 bits
    /// ([`registers::CHANNEL_RECEIVE_DESCRIPTOR_TAIL_POINTER_REGISTER`]), as one volatile 32-bit
    /// store.
    fn set_receive_tail(&mut self, tail_pointer_low_bits: u32);
    /// Write the transmit tail pointer's low 32 bits
    /// ([`registers::CHANNEL_TRANSMIT_DESCRIPTOR_TAIL_POINTER_REGISTER`]), as one volatile 32-bit
    /// store.
    fn set_transmit_tail(&mut self, tail_pointer_low_bits: u32);
    /// Order every region access before this against every access after it, as seen by the
    /// device. Called between filling a descriptor and the tail write that announces it, and
    /// between reading an ownership bit and reading the bytes it covers.
    fn barrier(&mut self);
}

/// Why a frame was not queued.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum TransmitError {
    /// Empty, or longer than [`MAXIMUM_FRAME_BYTES`].
    BadLength,
    /// Every descriptor is still the device's.
    Full,
    /// The data plane has not started: [`DataPlane::start`] has not yet succeeded.
    NotStarted,
}

/// Why [`DataPlane::start`] did not start the rings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum StartError {
    /// The controller's ring base or ring length registers do not name this region's rings:
    /// the controller was configured for other memory, or not at all. Nothing was written.
    RingsElsewhere,
    /// A DMA channel did not report itself stopped within the stop limit, so the rings could not
    /// be rewritten under it. The data plane is not started, and dropping it tries the stop again.
    DidNotStop,
}

/// How long [`stop_channels`] waits for the channels to report themselves stopped.
const STOP_LIMIT_MICROSECONDS: u64 = 10_000;
/// How often [`stop_channels`] looks.
const STOP_POLL_MICROSECONDS: u64 = 10;

/// **Stop channel 0's transmit and receive DMA and wait until both say so.** For each channel
/// whose start bit is set, clears its process-stopped status bit and then its start bit; then polls
/// the status register until each of those channels, and each channel in `pending`, has raised its
/// process-stopped bit. `pending` holds the process-stopped bits an earlier call cleared and never
/// saw raised: such a channel's start bit is already clear, but it may still be running, and its
/// status bit is left as it is so a late stop is still seen. A channel neither started nor pending
/// is taken as stopped, since nothing has started it since it last stopped. Returns the
/// process-stopped bits still not raised after [`STOP_LIMIT_MICROSECONDS`], zero when every channel
/// is stopped; the first look costs no delay, so channels that stop at once cost none.
///
/// Linux's `stmmac` and OpenBSD's `dwqe` clear the start bits and do not wait. Here the wait is
/// what lets the region be released afterwards: a channel still finishing a descriptor fetch or a
/// write-back still reaches the region.
pub(crate) fn stop_channels(hardware: &mut impl Hardware, pending: u32) -> u32 {
    let receive = hardware.read(registers::CHANNEL_RECEIVE_CONTROL_REGISTER);
    let transmit = hardware.read(registers::CHANNEL_TRANSMIT_CONTROL_REGISTER);
    let mut newly = 0;
    if receive & registers::CHANNEL_RECEIVE_CONTROL_START_RECEIVE != 0 {
        newly |= registers::CHANNEL_STATUS_RECEIVE_PROCESS_STOPPED;
    }
    if transmit & registers::CHANNEL_TRANSMIT_CONTROL_START_TRANSMISSION != 0 {
        newly |= registers::CHANNEL_STATUS_TRANSMIT_PROCESS_STOPPED;
    }
    if newly != 0 {
        hardware.write(registers::CHANNEL_STATUS_REGISTER, newly);
    }
    // A start bit already clear is written clear again, which changes nothing.
    hardware.write(
        registers::CHANNEL_RECEIVE_CONTROL_REGISTER,
        receive & !registers::CHANNEL_RECEIVE_CONTROL_START_RECEIVE,
    );
    hardware.write(
        registers::CHANNEL_TRANSMIT_CONTROL_REGISTER,
        transmit & !registers::CHANNEL_TRANSMIT_CONTROL_START_TRANSMISSION,
    );
    let wanted = newly | pending;
    let mut waited = 0;
    loop {
        let missing = wanted & !hardware.read(registers::CHANNEL_STATUS_REGISTER);
        if missing == 0 || waited >= STOP_LIMIT_MICROSECONDS {
            return missing;
        }
        hardware.delay_microseconds(STOP_POLL_MICROSECONDS);
        waited += STOP_POLL_MICROSECONDS;
    }
}

/// Do the ring base and length registers name the rings of the region at `bus_address`?
fn rings_are_at(hardware: &mut impl Hardware, bus_address: u64) -> bool {
    fn base(hardware: &mut impl Hardware, high: u32, low: u32) -> u64 {
        u64::from(hardware.read(high)) << 32 | u64::from(hardware.read(low))
    }
    let transmit = base(
        hardware,
        registers::CHANNEL_TRANSMIT_DESCRIPTOR_LIST_BASE_PHYSICAL_ADDRESS_HIGH_REGISTER,
        registers::CHANNEL_TRANSMIT_DESCRIPTOR_LIST_BASE_PHYSICAL_ADDRESS_LOW_REGISTER,
    );
    let receive = base(
        hardware,
        registers::CHANNEL_RECEIVE_DESCRIPTOR_LIST_BASE_PHYSICAL_ADDRESS_HIGH_REGISTER,
        registers::CHANNEL_RECEIVE_DESCRIPTOR_LIST_BASE_PHYSICAL_ADDRESS_LOW_REGISTER,
    );
    transmit == bus_address.wrapping_add(layout::TRANSMIT_RING)
        && receive == bus_address.wrapping_add(layout::RECEIVE_RING)
        && hardware.read(registers::CHANNEL_TRANSMIT_DESCRIPTOR_RING_LENGTH_IN_DESCRIPTORS_REGISTER)
            == u32::from(TRANSMIT_ENTRIES) - 1
        && hardware.read(registers::CHANNEL_RECEIVE_DESCRIPTOR_RING_LENGTH_IN_DESCRIPTORS_REGISTER)
            == u32::from(RECEIVE_ENTRIES) - 1
}

/// **The data plane**: the region and the channel it owns, and the receive and transmit loop over
/// them. Everything a network stack does to the device goes through this, so all of it runs on the
/// host against a simulated device.
///
/// The data plane owns the DMA region `R` and the channel `C` (channel 0's DMA register page, as
/// a [`Hardware`] and its [`Tails`]), and every call is safe: the one `unsafe` a caller writes is
/// the `unsafe impl` of [`DirectMemoryAccessRegion`] for its memory. Its own register writes are
/// the DMA page's: the two start bits, the status register's two process-stopped bits, and the
/// ring base, length and tail pointer registers.
///
/// A tail pointer is one past the last descriptor the device may use. On receive one descriptor,
/// the one just behind [`DataPlane::receive_cursor`], is always held back, so that "the device has
/// every descriptor" and "the device has none" are never the same tail address; each received frame
/// reposts it and holds back the slot just consumed.
///
/// # Dropping
///
/// Dropping a started data plane stops the device's DMA before it releases the region: it stops
/// both channels and waits until the controller says they stopped, then points both rings at
/// themselves, empty (each tail at its ring's base), so that a later
/// [`network_interface_controller::start`](crate::network_interface_controller::start) finds
/// nothing to fetch. If the controller never says the channels stopped, the data plane does not
/// release the region: it leaks the region and the channel, which is sound, since memory the
/// device may still write is never handed back. [`DataPlane::stop`] is the same stop with an
/// answer: the region and the channel back, or the data plane back when the channels did not
/// stop. A data plane that never started (no [`DataPlane::start`] got past its check of the ring
/// registers) never gave the device anything, and drops without touching it.
///
/// `core::mem::forget` on a data plane leaks the region with it, which is sound for the same
/// reason: the memory is never released while the device may reach it.
///
/// What the data plane trusts: that its [`Hardware`] and [`Tails`] are this controller's registers
/// and tell the truth, as `virtio-drivers` trusts its safe `Transport`. A second driver of the same
/// controller (another data plane, or a caller who restarts the DMA itself) can undo every stop
/// here; the crate cannot see one, and does not try.
///
/// # Examples
///
/// Start the rings, queue a frame, and poll. Here the region is ordinary memory at a made-up bus
/// address and the channel is registers that only remember their values, so nothing answers:
///
/// ```
/// use std::collections::BTreeMap;
/// use designware_ethernet::network_interface_controller::{self as controller, BusConfiguration, Identity};
/// use designware_ethernet::{
///     DataPlane, DirectMemoryAccessRegion, Hardware, MAXIMUM_FRAME_BYTES, StationMacAddress, Tails,
///     layout,
/// };
/// struct Memory(Vec<u8>);
/// // SAFETY: no device is at bus address 0x4000_0000 here: the channel below is plain
/// // registers, so nothing but these methods ever reads or writes the vector, which lives as long
/// // as the value, and the copies are plain loads and stores of memory no device shares.
/// unsafe impl DirectMemoryAccessRegion for Memory {
///     fn bus_address(&self) -> u64 { 0x4000_0000 }
///     fn read_u64(&self, at: u64) -> u64 { let mut b = [0; 8]; self.read_bytes(at, &mut b); u64::from_le_bytes(b) }
///     fn write_u64(&mut self, at: u64, value: u64) { self.write_bytes(at, &value.to_le_bytes()) }
///     fn read_bytes(&self, at: u64, out: &mut [u8]) { out.copy_from_slice(&self.0[at as usize..][..out.len()]) }
///     fn write_bytes(&mut self, at: u64, from: &[u8]) { self.0[at as usize..][..from.len()].copy_from_slice(from) }
/// }
/// /// Registers that remember what was written, with every channel always reporting itself stopped.
/// #[derive(Default)]
/// struct Registers(BTreeMap<u32, u32>);
/// impl Hardware for Registers {
///     fn read(&mut self, offset: u32) -> u32 {
///         if offset == 0x1160 { return u32::MAX; }
///         self.0.get(&offset).copied().unwrap_or(0)
///     }
///     fn write(&mut self, offset: u32, value: u32) { self.0.insert(offset, value); }
///     fn delay_microseconds(&mut self, _: u64) {}
/// }
/// impl Tails for Registers {
///     fn set_receive_tail(&mut self, value: u32) { self.write(0x1128, value) }
///     fn set_transmit_tail(&mut self, value: u32) { self.write(0x1120, value) }
///     fn barrier(&mut self) {}
/// }
/// let region = Memory(vec![0; layout::DIRECT_MEMORY_ACCESS_REGION_BYTES as usize]);
/// let mut channel = Registers::default();
/// let id = Identity::read(&mut channel);
/// let station = StationMacAddress::new([0x6c, 0xcf, 0x39, 0x00, 0x47, 0x2c]).unwrap();
/// controller::configure(&mut channel, &id, &BusConfiguration::new(16, 16), &region, station).unwrap();
/// let mut data_plane = DataPlane::new(region, channel);
/// data_plane.start().unwrap();
/// data_plane.transmit(&[0xff; 60]).unwrap();
/// let mut frame = [0; MAXIMUM_FRAME_BYTES];
/// assert_eq!(data_plane.receive(&mut frame), None);
/// assert_eq!(data_plane.dropped(), 0);
/// let (_region, _channel) = data_plane.stop().ok().unwrap();
/// ```
#[derive(Debug)]
pub struct DataPlane<R: DirectMemoryAccessRegion, C: Hardware + Tails> {
    rings: Rings,
    /// The region and the channel; `None` only once [`DataPlane::stop`] has handed them back or
    /// the drop has taken them.
    parts: Option<(R, C)>,
    /// The ring registers named this region at a [`DataPlane::start`]: from then on the device
    /// may hold descriptors in it, and the drop must stop it first.
    touched: bool,
    /// The process-stopped bits of channels this data plane told to stop and never saw stop.
    stopping: u32,
    /// The last [`DataPlane::start`] succeeded.
    running: bool,
}

impl<R: DirectMemoryAccessRegion, C: Hardware + Tails> DataPlane<R, C> {
    /// A data plane over `region`, driving the device through `channel`. It touches neither:
    /// [`DataPlane::start`] does.
    pub fn new(region: R, channel: C) -> DataPlane<R, C> {
        DataPlane {
            rings: Rings::new(),
            parts: Some((region, channel)),
            touched: false,
            stopping: 0,
            running: false,
        }
    }

    fn parts(&self) -> &(R, C) {
        self.parts
            .as_ref()
            .expect("the parts are taken only by stop and drop, which consume the data plane")
    }

    /// The region, to read. There is no `&mut` access: replacing the region under a running
    /// device would let it write memory the data plane no longer owns.
    pub fn region(&self) -> &R {
        &self.parts().0
    }

    /// The channel, to read. There is no `&mut` access, for the reason [`DataPlane::region`] gives.
    pub fn channel(&self) -> &C {
        &self.parts().1
    }

    /// Frames the device wrote that were not delivered, for any reason, wrapping at `u32::MAX`.
    /// It includes [`DataPlane::dropped_for_lack_of_room`].
    pub fn dropped(&self) -> u32 {
        self.rings.dropped
    }

    /// Of [`DataPlane::dropped`], the good frames lost because the caller's `out` was shorter than
    /// the frame, wrapping at `u32::MAX`. It stays zero for a caller that always offers
    /// [`MAXIMUM_FRAME_BYTES`]; the rest of `dropped` is frames the device marked bad or could not
    /// have meant.
    pub fn dropped_for_lack_of_room(&self) -> u32 {
        self.rings.dropped_for_lack_of_room
    }

    /// The receive descriptor the next [`DataPlane::receive`] looks at.
    pub fn receive_cursor(&self) -> u16 {
        self.rings.receive_next
    }

    /// **Start the rings over this region.** The controller must already be configured for this
    /// region
    /// ([`network_interface_controller::configure`](crate::network_interface_controller::configure)):
    /// the data plane first checks that the ring base and length registers name its rings, and
    /// refuses without writing anything when they do not. It then stops both channels and waits
    /// until they say so, rewrites both rings' base, length and tail registers (which sends each
    /// channel back to its ring's first descriptor), posts every receive descriptor but the last,
    /// clears the transmit ring, writes the receive tail and starts both channels. The three ring
    /// cursors go back to slot 0 with the rings, so a second call starts the same rings over;
    /// `dropped` keeps counting.
    ///
    /// # Errors
    ///
    /// [`StartError::RingsElsewhere`] when the ring registers name other memory, and
    /// [`StartError::DidNotStop`] when a channel did not stop within the stop limit. Either way the
    /// data plane is not started, and [`DataPlane::receive`] and [`DataPlane::transmit`] refuse
    /// until a start succeeds.
    pub fn start(&mut self) -> Result<(), StartError> {
        self.running = false;
        let (region, channel) = self.parts.as_mut().expect("parts present");
        let bus_address = region.bus_address();
        if !rings_are_at(channel, bus_address) {
            return Err(StartError::RingsElsewhere);
        }
        self.touched = true;
        self.stopping = stop_channels(channel, self.stopping);
        if self.stopping != 0 {
            return Err(StartError::DidNotStop);
        }
        network_interface_controller::program_descriptor_rings(channel, bus_address);
        self.rings.post(region, channel);
        let receive = channel.read(registers::CHANNEL_RECEIVE_CONTROL_REGISTER);
        channel.write(
            registers::CHANNEL_RECEIVE_CONTROL_REGISTER,
            receive | registers::CHANNEL_RECEIVE_CONTROL_START_RECEIVE,
        );
        let transmit = channel.read(registers::CHANNEL_TRANSMIT_CONTROL_REGISTER);
        channel.write(
            registers::CHANNEL_TRANSMIT_CONTROL_REGISTER,
            transmit | registers::CHANNEL_TRANSMIT_CONTROL_START_TRANSMISSION,
        );
        self.running = true;
        Ok(())
    }

    /// Take the next received frame into `out`, returning its length, or `None` when the device has
    /// written nothing new or the data plane is not started. A descriptor that holds no frame to
    /// deliver (an error, a context descriptor, a frame spanning descriptors, a length it could not
    /// have meant) is consumed and counted in `dropped` and the next tried, so one bad frame cannot
    /// stall the ring. One call looks at no more than [`RECEIVE_ENTRIES`] descriptors, so a device
    /// that keeps refilling the ring with error frames makes it return `None` and the caller polls
    /// again.
    ///
    /// `out` must hold [`MAXIMUM_FRAME_BYTES`] for no good frame to be lost. A frame longer than
    /// `out.len()` is consumed and gone, counted in both `dropped` and
    /// [`DataPlane::dropped_for_lack_of_room`], so a caller can tell its short buffer from a bad
    /// frame.
    pub fn receive(&mut self, out: &mut [u8]) -> Option<usize> {
        if !self.running {
            return None;
        }
        let (region, channel) = self.parts.as_mut().expect("parts present");
        self.rings.receive(region, channel, out)
    }

    /// **Is a frame, or a descriptor to drop, waiting for [`DataPlane::receive`]?** It reads the
    /// next descriptor's word 3 and takes nothing, so a poll loop can skip a sleep. `true` means the
    /// device has written that descriptor back; the frame it holds may still be dropped. `false`
    /// on a data plane that is not started.
    pub fn is_frame_waiting(&self) -> bool {
        self.running && self.rings.is_frame_waiting(self.region())
    }

    /// Queue `frame` for transmission.
    ///
    /// # Errors
    ///
    /// [`TransmitError::NotStarted`] before a [`DataPlane::start`] has succeeded,
    /// [`TransmitError::BadLength`] when `frame` is empty or longer than [`MAXIMUM_FRAME_BYTES`],
    /// and [`TransmitError::Full`] when every transmit descriptor is still the device's; nothing is
    /// queued in any of these cases.
    pub fn transmit(&mut self, frame: &[u8]) -> Result<(), TransmitError> {
        if !self.running {
            return Err(TransmitError::NotStarted);
        }
        let (region, channel) = self.parts.as_mut().expect("parts present");
        self.rings.transmit(region, channel, frame)
    }

    /// Is there a free transmit descriptor right now? Reclaims first. `false` on a data plane that
    /// is not started.
    pub fn can_transmit(&mut self) -> bool {
        if !self.running {
            return false;
        }
        let (region, _) = self.parts.as_mut().expect("parts present");
        self.rings.can_transmit(region)
    }

    /// **Stop the device's DMA and hand the region and the channel back**, the drop's stop with an
    /// answer ([`DataPlane`]'s section on dropping). A data plane that never started gives them
    /// back at once.
    ///
    /// # Errors
    ///
    /// The data plane itself, still owning both, when a channel did not stop within the stop
    /// limit: the device may still reach the region. Try again, or drop it, which leaks the region
    /// if the channels still do not stop.
    pub fn stop(mut self) -> Result<(R, C), DataPlane<R, C>> {
        if self.quiesce() {
            self.touched = false;
            self.running = false;
            Ok(self.parts.take().expect("parts present"))
        } else {
            self.running = false;
            Err(self)
        }
    }

    /// Stop both channels if this data plane may have given the device anything, then leave both
    /// rings empty. `true` when the device can no longer reach the region through these rings.
    fn quiesce(&mut self) -> bool {
        if !self.touched {
            return true;
        }
        let Some((region, channel)) = self.parts.as_mut() else {
            return true;
        };
        self.stopping = stop_channels(channel, self.stopping);
        if self.stopping != 0 {
            return false;
        }
        network_interface_controller::program_descriptor_rings(channel, region.bus_address());
        true
    }
}

impl<R: DirectMemoryAccessRegion, C: Hardware + Tails> Drop for DataPlane<R, C> {
    fn drop(&mut self) {
        if !self.quiesce() {
            // The device may still write the region: never release it.
            core::mem::forget(self.parts.take());
        }
    }
}

/// **The ring cursors and counters**, and the receive and transmit loop over a region and its
/// tails: what [`DataPlane`] runs, and what the coherence probe runs over a region it borrows.
#[derive(Debug)]
pub(crate) struct Rings {
    receive_next: u16,
    transmit_next: u16,
    transmit_clean: u16,
    pub(crate) dropped: u32,
    dropped_for_lack_of_room: u32,
}

impl Rings {
    /// Cursors at slot 0 and nothing counted.
    pub(crate) const fn new() -> Rings {
        Rings {
            receive_next: 0,
            transmit_next: 0,
            transmit_clean: 0,
            dropped: 0,
            dropped_for_lack_of_room: 0,
        }
    }

    /// The receive tail address for a ring whose held-back slot is `slot`.
    fn receive_tail(bus_address: u64, slot: u16) -> u32 {
        (bus_address + layout::receive_descriptor(slot)) as u32
    }

    /// The transmit tail address when `next` is the next free slot.
    fn transmit_tail(bus_address: u64, next: u16) -> u32 {
        (bus_address + layout::transmit_descriptor(next)) as u32
    }

    /// **Post every receive descriptor but the last and clear the transmit ring.** The ring base,
    /// length and tail registers must name this region with both tails at the ring bases (nothing
    /// available); the receive tail write here is what hands the device its buffers. The three
    /// cursors go back to slot 0.
    pub(crate) fn post(
        &mut self,
        region: &mut impl DirectMemoryAccessRegion,
        tails: &mut impl Tails,
    ) {
        let bus_address = region.bus_address();
        self.receive_next = 0;
        self.transmit_next = 0;
        self.transmit_clean = 0;
        for index in 0..RECEIVE_ENTRIES {
            let descriptor = layout::receive_descriptor(index);
            let [words_0_and_1, words_2_and_3] = if index == RECEIVE_ENTRIES - 1 {
                [0, 0]
            } else {
                receive_descriptor_words(bus_address + layout::receive_buffer(index))
            };
            region.write_u64(descriptor, words_0_and_1);
            region.write_u64(descriptor + 8, words_2_and_3);
        }
        for index in 0..TRANSMIT_ENTRIES {
            let descriptor = layout::transmit_descriptor(index);
            region.write_u64(descriptor, 0);
            region.write_u64(descriptor + 8, 0);
        }
        tails.barrier();
        tails.set_receive_tail(Rings::receive_tail(bus_address, RECEIVE_ENTRIES - 1));
    }

    /// [`DataPlane::receive`], over `region` and `tails`.
    pub(crate) fn receive(
        &mut self,
        region: &mut impl DirectMemoryAccessRegion,
        tails: &mut impl Tails,
        out: &mut [u8],
    ) -> Option<usize> {
        for _ in 0..RECEIVE_ENTRIES {
            let descriptor = layout::receive_descriptor(self.receive_next);
            let descriptor_word_3 = (region.read_u64(descriptor + 8) >> 32) as u32;
            let verdict = receive_verdict(descriptor_word_3, out.len());
            if verdict == ReceiveVerdict::NotYet {
                return None;
            }
            // The ownership bit was read before the bytes it covers, and nothing else stops a
            // weakly ordered CPU reading the buffer first.
            tails.barrier();
            let got = match verdict {
                ReceiveVerdict::Frame(n) => {
                    region.read_bytes(layout::receive_buffer(self.receive_next), &mut out[..n]);
                    Some(n)
                }
                ReceiveVerdict::NoRoom => {
                    self.dropped = self.dropped.wrapping_add(1);
                    self.dropped_for_lack_of_room = self.dropped_for_lack_of_room.wrapping_add(1);
                    None
                }
                ReceiveVerdict::Drop | ReceiveVerdict::NotYet => {
                    self.dropped = self.dropped.wrapping_add(1);
                    None
                }
            };
            // Repost the held-back slot behind this one, then hold this one back: its descriptor
            // is the device's write-back and not owned, so leaving it as it is keeps it out of the
            // device's reach until it is reposted in turn.
            let bus_address = region.bus_address();
            let behind = (self.receive_next + RECEIVE_ENTRIES - 1) % RECEIVE_ENTRIES;
            let [words_0_and_1, words_2_and_3] =
                receive_descriptor_words(bus_address + layout::receive_buffer(behind));
            let reposted_descriptor = layout::receive_descriptor(behind);
            region.write_u64(reposted_descriptor, words_0_and_1);
            region.write_u64(reposted_descriptor + 8, words_2_and_3);
            tails.barrier();
            tails.set_receive_tail(Rings::receive_tail(bus_address, self.receive_next));
            self.receive_next = (self.receive_next + 1) % RECEIVE_ENTRIES;
            if got.is_some() {
                return got;
            }
        }
        None
    }

    /// [`DataPlane::is_frame_waiting`], over `region`.
    pub(crate) fn is_frame_waiting(&self, region: &impl DirectMemoryAccessRegion) -> bool {
        let descriptor = layout::receive_descriptor(self.receive_next);
        let descriptor_word_3 = (region.read_u64(descriptor + 8) >> 32) as u32;
        receive_verdict(descriptor_word_3, MAXIMUM_FRAME_BYTES) != ReceiveVerdict::NotYet
    }

    /// [`DataPlane::transmit`], over `region` and `tails`.
    pub(crate) fn transmit(
        &mut self,
        region: &mut impl DirectMemoryAccessRegion,
        tails: &mut impl Tails,
        frame: &[u8],
    ) -> Result<(), TransmitError> {
        if frame.is_empty() || frame.len() > MAXIMUM_FRAME_BYTES {
            return Err(TransmitError::BadLength);
        }
        self.reclaim(region);
        let next = (self.transmit_next + 1) % TRANSMIT_ENTRIES;
        if next == self.transmit_clean {
            return Err(TransmitError::Full);
        }
        let bus_address = region.bus_address();
        region.write_bytes(layout::transmit_buffer(self.transmit_next), frame);
        let descriptor = layout::transmit_descriptor(self.transmit_next);
        let [words_0_and_1, words_2_and_3] = transmit_descriptor_words(
            bus_address + layout::transmit_buffer(self.transmit_next),
            frame.len() as u16,
        );
        region.write_u64(descriptor, words_0_and_1);
        // Word 3, with the ownership bit, goes last and in one store with word 2.
        region.write_u64(descriptor + 8, words_2_and_3);
        tails.barrier();
        self.transmit_next = next;
        tails.set_transmit_tail(Rings::transmit_tail(bus_address, next));
        Ok(())
    }

    /// [`DataPlane::can_transmit`], over `region`.
    pub(crate) fn can_transmit(&mut self, region: &impl DirectMemoryAccessRegion) -> bool {
        self.reclaim(region);
        (self.transmit_next + 1) % TRANSMIT_ENTRIES != self.transmit_clean
    }

    /// Move the clean cursor past every descriptor the device has handed back.
    fn reclaim(&mut self, region: &impl DirectMemoryAccessRegion) {
        for _ in 0..TRANSMIT_ENTRIES {
            if self.transmit_clean == self.transmit_next {
                break;
            }
            let descriptor_word_3 = (region
                .read_u64(layout::transmit_descriptor(self.transmit_clean) + 8)
                >> 32) as u32;
            if descriptor_word_3 & TRANSMIT_DESCRIPTOR_WORD_3_OWNED_BY_DEVICE != 0 {
                break;
            }
            self.transmit_clean = (self.transmit_clean + 1) % TRANSMIT_ENTRIES;
        }
    }
}
