//! **The data plane**: the region and channel a driver supplies, and the receive and transmit loop
//! over them.

use super::*;
use memory_address_kinds::VirtualDeviceAddress;

/// **The DMA region, as the data plane reads and writes it, and where the device sees it.** A
/// network-stack half implements it over its mapping of the region, a kernel half over the same
/// region during the bring-up's coherence probe; the host tests implement it over a simulated
/// memory. `e1000e`'s `DirectMemoryAccessRegion`, with the same shape and the same contract.
///
/// The trait is `unsafe` because the device reaches the memory behind the compiler's back, at the
/// address [`DirectMemoryAccessRegion::direct_memory_access_bus_address`] reports: a wrong address, or memory released
/// while the device still holds it, lets the device write memory Rust has given to something
/// else. Its implementation is the one `unsafe` a caller writes; every call into the crate is safe.
///
/// What the crate guarantees: every offset is in bytes from the region's base, lies inside
/// [`layout::DIRECT_MEMORY_ACCESS_REGION_BYTES`], or inside the
/// [`SizedDirectMemoryAccessRegion::REGION_BYTES`] of a region that states it (the Kani
/// harnesses prove it), and is a multiple of 8 for the `u64` methods. A [`DataPlane`] stops the device's DMA before it gives the region
/// up. What may be assumed: device DMA is coherent with the CPU's caches, so an implementation does
/// no cache maintenance; [`cache_coherence`](crate::cache_coherence) measures it once per bring-up
/// and refuses a machine that is not coherent before any frame moves.
///
/// # Safety
///
/// An implementation promises, for every value of the type, for as long as the value lives:
///
/// 1. **The reported bus address is where the device sees this memory.** For every offset below
///    [`layout::DIRECT_MEMORY_ACCESS_REGION_BYTES`], the controller's DMA at bus address
///    `direct_memory_access_bus_address() + offset` reaches the byte the methods reach at
///    `offset`, and [`DirectMemoryAccessRegion::direct_memory_access_bus_address`] answers the
///    same on every call.
/// 2. **The memory is valid for the region's length**: that many bytes, readable and writable
///    through the methods, and contiguous as the device sees it.
/// 3. **No one else accesses the memory except through this trait.** Nothing but these methods and
///    the controller's DMA reads or writes it, except through another value of a type that keeps
///    these promises.
/// 4. **It stays mapped for as long as the value lives.** Dropping the value may release it.
/// 5. **Every method is a volatile access** (`core::ptr::read_volatile` and `write_volatile`, or a
///    copy built from them): a read is never served from an earlier one, and a write is never
///    dropped or merged. `&self` on the reads is a borrow of the mapping, not a promise that the
///    memory does not change. Ordering against the device is [`Tails::barrier`]'s.
///
/// An implementation over ordinary memory with a made-up address, as the README's example is,
/// keeps the promises only because nothing at that address is a device.
#[allow(unsafe_code)]
pub unsafe trait DirectMemoryAccessRegion {
    /// Where the device sees byte 0 of the region: the address descriptors name and the ring base
    /// registers hold, as a [`VirtualDeviceAddress`] so no processor or physical address can stand
    /// in for it.
    #[doc(alias = "bus address")]
    #[doc(alias = "dma_addr_t")]
    fn direct_memory_access_bus_address(&self) -> VirtualDeviceAddress;
    /// Read the little-endian `u64` at `offset`, as one volatile 64-bit load.
    fn read_u64(&self, offset: u64) -> u64;
    /// Write `value` at `offset`, little-endian, as one volatile 64-bit store.
    fn write_u64(&mut self, offset: u64, value: u64);
    /// Copy `out.len()` bytes starting at `offset` into `out`, by volatile loads.
    fn read_bytes(&self, offset: u64, out: &mut [u8]);
    /// Copy `source` to `offset`, by volatile stores.
    fn write_bytes(&mut self, offset: u64, source: &[u8]);
}

/// **How many bytes a [`DirectMemoryAccessRegion`] holds**, which rings of sizes the caller
/// chooses need: [`DataPlane::with_ring_entries`] and
/// [`configure_with_ring_entries`](crate::network_interface_controller::configure_with_ring_entries)
/// take a region that implements it, and
/// [`bring_up_with_motorcomm_yt8531_and_ring_entries`](crate::bring_up::bring_up_with_motorcomm_yt8531_and_ring_entries)
/// a [`Port`](crate::bring_up::Port) that does. A [`layout::DirectMemoryAccessRegionLayout`] larger than
/// `REGION_BYTES` does not compile there, so a region is never handed rings it has no room for.
/// The default rings need neither.
///
/// # Safety
///
/// On a [`DirectMemoryAccessRegion`], every promise of its `# Safety` section holds for every
/// offset below `REGION_BYTES`, not only below [`layout::DIRECT_MEMORY_ACCESS_REGION_BYTES`]. On a
/// [`Port`](crate::bring_up::Port), the same holds for every region it lends.
#[allow(unsafe_code)]
pub unsafe trait SizedDirectMemoryAccessRegion {
    /// How many bytes the region holds, all of them covered by the `# Safety` promises.
    const REGION_BYTES: u64;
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
/// processor keeps stores in order and loads in order; on `aarch64` it is `dmb osh` (the Arm
/// Architecture Reference Manual's `dmb oshst` and `dmb oshld` are its store and load halves); on
/// `riscv64`, the JH7110's architecture, it is `fence iorw, iorw` (its narrower fences order a
/// store before a register write with `fence w, o` and two loads with `fence r, r`).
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

impl core::fmt::Display for TransmitError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            TransmitError::BadLength => "the frame is empty or longer than the largest frame",
            TransmitError::Full => "every transmit descriptor is still the device's",
            TransmitError::NotStarted => "the data plane has not started",
        })
    }
}

impl core::error::Error for TransmitError {}

/// The device's DMA did not stop: [`DataPlane::stop`] cleared both channels' start bits and a
/// channel had not raised its process-stopped bit when the stop limit ran out. The region was
/// leaked with `core::mem::forget` rather than released, since the device may still write it; the
/// registers come back here, to report the device or to reset it.
pub struct StopError<D> {
    pub(crate) registers: D,
}

impl<D> StopError<D> {
    /// The registers, to reset the device or report it.
    pub fn into_inner(self) -> D {
        self.registers
    }
}

impl<D> core::fmt::Debug for StopError<D> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("StopError").finish_non_exhaustive()
    }
}

impl<D> core::fmt::Display for StopError<D> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("a DMA channel was still running when the stop limit ran out")
    }
}

impl<D> core::error::Error for StopError<D> {}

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

impl core::fmt::Display for StartError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            StartError::RingsElsewhere => {
                "the controller's ring registers do not name this region's rings"
            }
            StartError::DidNotStop => "a DMA channel did not stop within the stop limit",
        })
    }
}

impl core::error::Error for StartError {}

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
/// OpenBSD's `dwqe_down` and FreeBSD's `eqos` clear the start bits and do not wait. Here the wait is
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

/// Do the ring base and length registers name the rings of the region at `bus_address`, of
/// `RECEIVE_RING_ENTRIES` and `TRANSMIT_RING_ENTRIES` descriptors?
fn rings_are_at<const RECEIVE_RING_ENTRIES: u16, const TRANSMIT_RING_ENTRIES: u16>(
    hardware: &mut impl Hardware,
    bus_address: u64,
) -> bool {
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
            == u32::from(TRANSMIT_RING_ENTRIES) - 1
        && hardware.read(registers::CHANNEL_RECEIVE_DESCRIPTOR_RING_LENGTH_IN_DESCRIPTORS_REGISTER)
            == u32::from(RECEIVE_RING_ENTRIES) - 1
}

/// **The data plane**: the region and the channel it owns, and the receive and transmit loop over
/// them. Everything a network stack does to the device goes through this, so all of it runs on the
/// host against a simulated device. The crate's example starts one, sends a frame and stops it.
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
/// The rings hold `RECEIVE_RING_ENTRIES` and `TRANSMIT_RING_ENTRIES` descriptors, by default
/// [`RECEIVE_ENTRIES`] and [`TRANSMIT_ENTRIES`]; [`DataPlane::with_ring_entries`] takes others.
///
/// # Dropping and leaking
///
/// Dropping a started data plane stops the device's DMA before it releases the region: it stops
/// both channels and waits until the controller says they stopped, then points both rings at
/// themselves, empty (each tail at its ring's base), so that a later
/// [`network_interface_controller::start`](crate::network_interface_controller::start) finds
/// nothing to fetch. If the controller never says the channels stopped, the data plane does not
/// release the region: it leaks the region and the channel, which is sound, since memory the
/// device may still write is never handed back. [`DataPlane::stop`] is the same stop with an
/// answer. A data plane that never started (no [`DataPlane::start`] got past its check of the ring
/// registers) never gave the device anything, and drops without touching it. `core::mem::forget`
/// leaks the region too, which is sound for the same reason.
///
/// What the data plane trusts: that its [`Hardware`] and [`Tails`] are this controller's registers
/// and tell the truth, as `virtio-drivers` trusts its safe `Transport`. A second driver of the same
/// controller (another data plane, or a caller who restarts the DMA itself) can undo every stop
/// here; the crate cannot see one, and does not try.
#[derive(Debug)]
pub struct DataPlane<
    R: DirectMemoryAccessRegion,
    C: Hardware + Tails,
    const RECEIVE_RING_ENTRIES: u16 = { RECEIVE_ENTRIES },
    const TRANSMIT_RING_ENTRIES: u16 = { TRANSMIT_ENTRIES },
> {
    rings: Rings<RECEIVE_RING_ENTRIES, TRANSMIT_RING_ENTRIES>,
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
    /// A data plane over `region`, driving the device through `channel`, with the default ring
    /// sizes. It touches neither: [`DataPlane::start`] does.
    pub fn new(region: R, channel: C) -> DataPlane<R, C> {
        DataPlane::over(region, channel)
    }
}

impl<
    R: DirectMemoryAccessRegion + SizedDirectMemoryAccessRegion,
    C: Hardware + Tails,
    const RECEIVE_RING_ENTRIES: u16,
    const TRANSMIT_RING_ENTRIES: u16,
> DataPlane<R, C, RECEIVE_RING_ENTRIES, TRANSMIT_RING_ENTRIES>
{
    /// [`DataPlane::new`] for rings of the sizes the type names, over a region that states its
    /// size. Sizes [`layout::DirectMemoryAccessRegionLayout`] refuses, or a layout over its `REGION_BYTES`, do not
    /// compile: the second example is the first with a region of the default layout's size.
    ///
    /// # Examples
    ///
    /// ```
    /// use designware_ethernet_quality_of_service::{layout::DirectMemoryAccessRegionLayout, *};
    /// use memory_address_kinds::VirtualDeviceAddress; struct Region; struct Channel;
    /// // SAFETY, for both impls: no device ever reaches this memory, and the methods touch none.
    /// unsafe impl SizedDirectMemoryAccessRegion for Region { const REGION_BYTES: u64 = DirectMemoryAccessRegionLayout::<256, 64>::DIRECT_MEMORY_ACCESS_REGION_BYTES; }
    /// unsafe impl DirectMemoryAccessRegion for Region {
    ///     fn direct_memory_access_bus_address(&self) -> VirtualDeviceAddress { VirtualDeviceAddress::new(0x4000_0000) }
    ///     fn read_u64(&self, _: u64) -> u64 { 0 }
    ///     fn write_u64(&mut self, _: u64, _: u64) {}
    ///     fn read_bytes(&self, _: u64, out: &mut [u8]) { out.fill(0) }
    ///     fn write_bytes(&mut self, _: u64, _: &[u8]) {}
    /// }
    /// impl Hardware for Channel { fn read(&mut self, _: u32) -> u32 { 0 } fn write(&mut self, _: u32, _: u32) {} fn delay_microseconds(&mut self, _: u64) {} }
    /// impl Tails for Channel { fn set_receive_tail(&mut self, _: u32) {} fn set_transmit_tail(&mut self, _: u32) {} fn barrier(&mut self) {} }
    /// let data_plane = DataPlane::<_, _, 256, 64>::with_ring_entries(Region, Channel);
    /// assert_eq!(data_plane.receive_cursor(), 0);
    /// ```
    ///
    /// ```compile_fail
    /// use designware_ethernet_quality_of_service::{layout, *};
    /// use memory_address_kinds::VirtualDeviceAddress; struct Region; struct Channel;
    /// // SAFETY, for both impls: no device ever reaches this memory, and the methods touch none.
    /// unsafe impl SizedDirectMemoryAccessRegion for Region { const REGION_BYTES: u64 = layout::DIRECT_MEMORY_ACCESS_REGION_BYTES; }
    /// unsafe impl DirectMemoryAccessRegion for Region {
    ///     fn direct_memory_access_bus_address(&self) -> VirtualDeviceAddress { VirtualDeviceAddress::new(0x4000_0000) }
    ///     fn read_u64(&self, _: u64) -> u64 { 0 }
    ///     fn write_u64(&mut self, _: u64, _: u64) {}
    ///     fn read_bytes(&self, _: u64, out: &mut [u8]) { out.fill(0) }
    ///     fn write_bytes(&mut self, _: u64, _: &[u8]) {}
    /// }
    /// impl Hardware for Channel { fn read(&mut self, _: u32) -> u32 { 0 } fn write(&mut self, _: u32, _: u32) {} fn delay_microseconds(&mut self, _: u64) {} }
    /// impl Tails for Channel { fn set_receive_tail(&mut self, _: u32) {} fn set_transmit_tail(&mut self, _: u32) {} fn barrier(&mut self) {} }
    /// let _ = DataPlane::<_, _, 256, 64>::with_ring_entries(Region, Channel);
    /// ```
    pub fn with_ring_entries(region: R, channel: C) -> Self {
        region_holds_layout::<R, RECEIVE_RING_ENTRIES, TRANSMIT_RING_ENTRIES>();
        DataPlane::over(region, channel)
    }
}

impl<
    R: DirectMemoryAccessRegion,
    C: Hardware + Tails,
    const RECEIVE_RING_ENTRIES: u16,
    const TRANSMIT_RING_ENTRIES: u16,
> DataPlane<R, C, RECEIVE_RING_ENTRIES, TRANSMIT_RING_ENTRIES>
{
    /// A data plane over `region` and `channel` with nothing started and nothing touched.
    fn over(region: R, channel: C) -> Self {
        let () = layout::DirectMemoryAccessRegionLayout::<
            RECEIVE_RING_ENTRIES,
            TRANSMIT_RING_ENTRIES,
        >::RINGS_FIT_THEIR_PAGES;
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

    /// The registers, to read: channel 0's DMA register page. There is no `&mut` access, for the
    /// reason [`DataPlane::region`] gives.
    pub fn registers(&self) -> &C {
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
        let bus_address = region.direct_memory_access_bus_address().get();
        if !rings_are_at::<RECEIVE_RING_ENTRIES, TRANSMIT_RING_ENTRIES>(channel, bus_address) {
            return Err(StartError::RingsElsewhere);
        }
        self.touched = true;
        self.stopping = stop_channels(channel, self.stopping);
        if self.stopping != 0 {
            return Err(StartError::DidNotStop);
        }
        network_interface_controller::program_descriptor_rings::<
            RECEIVE_RING_ENTRIES,
            TRANSMIT_RING_ENTRIES,
        >(channel, bus_address);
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
    /// stall the ring. One call looks at no more than the receive ring's descriptors, so a device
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

    /// **Stop the device's DMA and hand the region and the registers back**, the drop's stop with
    /// an answer ([`DataPlane`]'s section on dropping and leaking). A data plane that never
    /// started gives them back at once.
    ///
    /// # Errors
    ///
    /// [`StopError`], holding the registers, when a channel did not stop within the stop limit.
    /// The region is leaked then, never returned: the device may still write it.
    ///
    /// # Dropping and leaking
    ///
    /// Dropping a data plane stops the device the same way and drops the region only if the
    /// device stopped; if it did not, the region is leaked rather than released under a device
    /// that may still write it. Leaking the data plane itself (`core::mem::forget`) leaks the
    /// region with it, which is sound for the same reason: the memory is never handed back, so
    /// nothing else can be given it while the device runs.
    pub fn stop(mut self) -> Result<(R, C), StopError<C>> {
        let stopped = self.quiesce();
        self.touched = false;
        self.running = false;
        let (region, registers) = self.parts.take().expect("parts present");
        if stopped {
            Ok((region, registers))
        } else {
            core::mem::forget(region);
            Err(StopError { registers })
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
        network_interface_controller::program_descriptor_rings::<
            RECEIVE_RING_ENTRIES,
            TRANSMIT_RING_ENTRIES,
        >(channel, region.direct_memory_access_bus_address().get());
        true
    }
}

impl<
    R: DirectMemoryAccessRegion,
    C: Hardware + Tails,
    const RECEIVE_RING_ENTRIES: u16,
    const TRANSMIT_RING_ENTRIES: u16,
> Drop for DataPlane<R, C, RECEIVE_RING_ENTRIES, TRANSMIT_RING_ENTRIES>
{
    fn drop(&mut self) {
        if !self.quiesce() {
            // The device may still write the region: never release it.
            core::mem::forget(self.parts.take());
        }
    }
}

/// **The ring cursors and counters**, and the receive and transmit loop over a region and its
/// tails, for rings of `RECEIVE_RING_ENTRIES` and `TRANSMIT_RING_ENTRIES` descriptors: what
/// [`DataPlane`] runs, and what the coherence probe runs over a region it borrows.
#[derive(Debug)]
pub(crate) struct Rings<const RECEIVE_RING_ENTRIES: u16, const TRANSMIT_RING_ENTRIES: u16> {
    receive_next: u16,
    transmit_next: u16,
    transmit_clean: u16,
    pub(crate) dropped: u32,
    dropped_for_lack_of_room: u32,
}

impl<const RECEIVE_RING_ENTRIES: u16, const TRANSMIT_RING_ENTRIES: u16>
    Rings<RECEIVE_RING_ENTRIES, TRANSMIT_RING_ENTRIES>
{
    /// Cursors at slot 0 and nothing counted.
    pub(crate) const fn new() -> Self {
        Rings {
            receive_next: 0,
            transmit_next: 0,
            transmit_clean: 0,
            dropped: 0,
            dropped_for_lack_of_room: 0,
        }
    }

    /// Receive descriptor `index`'s offset in this layout.
    const fn layout_receive_descriptor(index: u16) -> u64 {
        layout::DirectMemoryAccessRegionLayout::<RECEIVE_RING_ENTRIES, TRANSMIT_RING_ENTRIES>::receive_descriptor(
            index,
        )
    }
    /// Transmit descriptor `index`'s offset in this layout.
    const fn layout_transmit_descriptor(index: u16) -> u64 {
        layout::DirectMemoryAccessRegionLayout::<RECEIVE_RING_ENTRIES, TRANSMIT_RING_ENTRIES>::transmit_descriptor(
            index,
        )
    }
    /// Receive buffer `index`'s offset in this layout.
    const fn layout_receive_buffer(index: u16) -> u64 {
        layout::DirectMemoryAccessRegionLayout::<RECEIVE_RING_ENTRIES, TRANSMIT_RING_ENTRIES>::receive_buffer(index)
    }
    /// Transmit buffer `index`'s offset in this layout.
    const fn layout_transmit_buffer(index: u16) -> u64 {
        layout::DirectMemoryAccessRegionLayout::<RECEIVE_RING_ENTRIES, TRANSMIT_RING_ENTRIES>::transmit_buffer(index)
    }

    /// The receive tail address for a ring whose held-back slot is `slot`.
    fn receive_tail(bus_address: u64, slot: u16) -> u32 {
        (bus_address + Self::layout_receive_descriptor(slot)) as u32
    }

    /// The transmit tail address when `next` is the next free slot.
    fn transmit_tail(bus_address: u64, next: u16) -> u32 {
        (bus_address + Self::layout_transmit_descriptor(next)) as u32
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
        let bus_address = region.direct_memory_access_bus_address().get();
        self.receive_next = 0;
        self.transmit_next = 0;
        self.transmit_clean = 0;
        for index in 0..RECEIVE_RING_ENTRIES {
            let descriptor = Self::layout_receive_descriptor(index);
            let [words_0_and_1, words_2_and_3] = if index == RECEIVE_RING_ENTRIES - 1 {
                [0, 0]
            } else {
                receive_descriptor_words(bus_address + Self::layout_receive_buffer(index))
            };
            region.write_u64(descriptor, words_0_and_1);
            region.write_u64(descriptor + 8, words_2_and_3);
        }
        for index in 0..TRANSMIT_RING_ENTRIES {
            let descriptor = Self::layout_transmit_descriptor(index);
            region.write_u64(descriptor, 0);
            region.write_u64(descriptor + 8, 0);
        }
        tails.barrier();
        tails.set_receive_tail(Self::receive_tail(bus_address, RECEIVE_RING_ENTRIES - 1));
    }

    /// [`DataPlane::receive`], over `region` and `tails`.
    pub(crate) fn receive(
        &mut self,
        region: &mut impl DirectMemoryAccessRegion,
        tails: &mut impl Tails,
        out: &mut [u8],
    ) -> Option<usize> {
        for _ in 0..RECEIVE_RING_ENTRIES {
            let descriptor = Self::layout_receive_descriptor(self.receive_next);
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
                    region.read_bytes(
                        Self::layout_receive_buffer(self.receive_next),
                        &mut out[..n],
                    );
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
            let bus_address = region.direct_memory_access_bus_address().get();
            let behind = (self.receive_next + RECEIVE_RING_ENTRIES - 1) % RECEIVE_RING_ENTRIES;
            let [words_0_and_1, words_2_and_3] =
                receive_descriptor_words(bus_address + Self::layout_receive_buffer(behind));
            let reposted_descriptor = Self::layout_receive_descriptor(behind);
            region.write_u64(reposted_descriptor, words_0_and_1);
            region.write_u64(reposted_descriptor + 8, words_2_and_3);
            tails.barrier();
            tails.set_receive_tail(Self::receive_tail(bus_address, self.receive_next));
            self.receive_next = (self.receive_next + 1) % RECEIVE_RING_ENTRIES;
            if got.is_some() {
                return got;
            }
        }
        None
    }

    /// [`DataPlane::is_frame_waiting`], over `region`.
    pub(crate) fn is_frame_waiting(&self, region: &impl DirectMemoryAccessRegion) -> bool {
        let descriptor = Self::layout_receive_descriptor(self.receive_next);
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
        let next = (self.transmit_next + 1) % TRANSMIT_RING_ENTRIES;
        if next == self.transmit_clean {
            return Err(TransmitError::Full);
        }
        let bus_address = region.direct_memory_access_bus_address().get();
        region.write_bytes(Self::layout_transmit_buffer(self.transmit_next), frame);
        let descriptor = Self::layout_transmit_descriptor(self.transmit_next);
        let [words_0_and_1, words_2_and_3] = transmit_descriptor_words(
            bus_address + Self::layout_transmit_buffer(self.transmit_next),
            frame.len() as u16,
        );
        region.write_u64(descriptor, words_0_and_1);
        // Word 3, with the ownership bit, goes last and in one store with word 2.
        region.write_u64(descriptor + 8, words_2_and_3);
        tails.barrier();
        self.transmit_next = next;
        tails.set_transmit_tail(Self::transmit_tail(bus_address, next));
        Ok(())
    }

    /// [`DataPlane::can_transmit`], over `region`.
    pub(crate) fn can_transmit(&mut self, region: &impl DirectMemoryAccessRegion) -> bool {
        self.reclaim(region);
        (self.transmit_next + 1) % TRANSMIT_RING_ENTRIES != self.transmit_clean
    }

    /// Move the clean cursor past every descriptor the device has handed back.
    fn reclaim(&mut self, region: &impl DirectMemoryAccessRegion) {
        for _ in 0..TRANSMIT_RING_ENTRIES {
            if self.transmit_clean == self.transmit_next {
                break;
            }
            let descriptor_word_3 = (region
                .read_u64(Self::layout_transmit_descriptor(self.transmit_clean) + 8)
                >> 32) as u32;
            if descriptor_word_3 & TRANSMIT_DESCRIPTOR_WORD_3_OWNED_BY_DEVICE != 0 {
                break;
            }
            self.transmit_clean = (self.transmit_clean + 1) % TRANSMIT_RING_ENTRIES;
        }
    }
}

/// **`R` holds the layout of rings of `RECEIVE_RING_ENTRIES` and `TRANSMIT_RING_ENTRIES`
/// descriptors**, checked when the compiler builds the caller: a data plane or a configuration
/// over a region too small for its rings does not compile. Reading it also checks the sizes
/// ([`layout::DirectMemoryAccessRegionLayout`]).
pub(crate) const fn region_holds_layout<
    R: SizedDirectMemoryAccessRegion,
    const RECEIVE_RING_ENTRIES: u16,
    const TRANSMIT_RING_ENTRIES: u16,
>() {
    const {
        assert!(
            layout::DirectMemoryAccessRegionLayout::<RECEIVE_RING_ENTRIES, TRANSMIT_RING_ENTRIES>::DIRECT_MEMORY_ACCESS_REGION_BYTES
                <= R::REGION_BYTES,
            "the region is smaller than the layout of its rings"
        );
    }
}
