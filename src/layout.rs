//! **Where each region of the DMA block sits**: the rings and buffers, as offsets from its start.
//!
//! [`DirectMemoryAccessRegionLayout`](crate::layout::DirectMemoryAccessRegionLayout) places rings of any size the caller chooses, and the free items here are its
//! default, the sixty-four receive and sixteen transmit descriptors of [`RECEIVE_ENTRIES`] and
//! [`TRANSMIT_ENTRIES`].

use super::{BUFFER_BYTES, DESCRIPTOR_BYTES, PAGE, RECEIVE_ENTRIES, TRANSMIT_ENTRIES};
/// The receive descriptor ring.
pub(crate) const RECEIVE_RING: u64 = 0;
// Zero is load-bearing: `configure` writes the receive ring's base as `region + RECEIVE_RING`,
// and only while this is zero does that word read the same with the plus swapped for a minus.
const _: () = assert!(RECEIVE_RING == 0);
/// The transmit descriptor ring.
pub(crate) const TRANSMIT_RING: u64 = PAGE;
/// The first receive buffer.
pub(crate) const RECEIVE_BUFFERS: u64 = 2 * PAGE;

/// The most descriptors either ring may hold: each ring has one page, and a page holds 256
/// descriptors of [`DESCRIPTOR_BYTES`].
pub const MAXIMUM_RING_ENTRIES: u16 = (PAGE / DESCRIPTOR_BYTES) as u16;

/// **The region's layout for rings of `RECEIVE_RING_ENTRIES` receive and `TRANSMIT_RING_ENTRIES`
/// transmit descriptors**, by default the crate's sixty-four and sixteen. The shape is the same
/// for every size: the receive ring in the first page, the transmit ring in the second, then one
/// [`BUFFER_BYTES`] buffer per receive descriptor and one per transmit descriptor, so only the
/// buffers grow with the rings. The type is never built; it names the offsets.
///
/// Each ring holds from 2 to [`MAXIMUM_RING_ENTRIES`] descriptors: one fewer than two leaves a
/// receive ring with nothing to post (one slot is always held back) and a transmit ring that is
/// always full, and more would not fit the ring's page. A size outside that range does not
/// compile:
///
/// ```compile_fail
/// use designware_ethernet_quality_of_service::layout::DirectMemoryAccessRegionLayout;
/// let _ = DirectMemoryAccessRegionLayout::<257, 16>::DIRECT_MEMORY_ACCESS_REGION_BYTES;
/// ```
///
/// ```compile_fail
/// use designware_ethernet_quality_of_service::layout::DirectMemoryAccessRegionLayout;
/// let _ = DirectMemoryAccessRegionLayout::<64, 1>::DIRECT_MEMORY_ACCESS_REGION_BYTES;
/// ```
///
/// ```compile_fail
/// use designware_ethernet_quality_of_service::layout::DirectMemoryAccessRegionLayout;
/// let _ = DirectMemoryAccessRegionLayout::<0, 16>::receive_descriptor(0);
/// ```
///
/// ```
/// use designware_ethernet_quality_of_service::layout::{self, DirectMemoryAccessRegionLayout};
/// assert_eq!(DirectMemoryAccessRegionLayout::<256, 64>::DIRECT_MEMORY_ACCESS_REGION_BYTES, 0x2_2000 + 256 * 2048);
/// assert_eq!(<DirectMemoryAccessRegionLayout>::DIRECT_MEMORY_ACCESS_REGION_BYTES, layout::DIRECT_MEMORY_ACCESS_REGION_BYTES);
/// ```
#[derive(Debug)]
pub enum DirectMemoryAccessRegionLayout<
    const RECEIVE_RING_ENTRIES: u16 = { RECEIVE_ENTRIES },
    const TRANSMIT_RING_ENTRIES: u16 = { TRANSMIT_ENTRIES },
> {}

impl<const RECEIVE_RING_ENTRIES: u16, const TRANSMIT_RING_ENTRIES: u16>
    DirectMemoryAccessRegionLayout<RECEIVE_RING_ENTRIES, TRANSMIT_RING_ENTRIES>
{
    /// The sizes are in range and the region fits below 4 GiB, which the 32-bit tail pointers
    /// need. Every item below reads it, so a layout of sizes out of range fails to compile
    /// wherever it is used.
    pub(crate) const RINGS_FIT_THEIR_PAGES: () = assert!(
        RECEIVE_RING_ENTRIES >= 2
            && RECEIVE_RING_ENTRIES <= MAXIMUM_RING_ENTRIES
            && TRANSMIT_RING_ENTRIES >= 2
            && TRANSMIT_RING_ENTRIES <= MAXIMUM_RING_ENTRIES
            && RECEIVE_RING_ENTRIES as u64 * DESCRIPTOR_BYTES <= TRANSMIT_RING - RECEIVE_RING
            && TRANSMIT_RING_ENTRIES as u64 * DESCRIPTOR_BYTES <= RECEIVE_BUFFERS - TRANSMIT_RING
            && RECEIVE_BUFFERS
                + (RECEIVE_RING_ENTRIES as u64 + TRANSMIT_RING_ENTRIES as u64) * BUFFER_BYTES
                <= 1 << 32,
        "each ring holds from 2 to 256 descriptors"
    );

    /// The first transmit buffer.
    pub(crate) const TRANSMIT_BUFFERS: u64 = {
        let () = Self::RINGS_FIT_THEIR_PAGES;
        RECEIVE_BUFFERS + RECEIVE_RING_ENTRIES as u64 * BUFFER_BYTES
    };

    /// The size in bytes of the `DirectMemoryAccessRegion` the controller reads and writes.
    pub const DIRECT_MEMORY_ACCESS_REGION_BYTES: u64 =
        Self::TRANSMIT_BUFFERS + TRANSMIT_RING_ENTRIES as u64 * BUFFER_BYTES;

    /// The size in pages of the `DirectMemoryAccessRegion`.
    pub const DIRECT_MEMORY_ACCESS_REGION_PAGES: u64 =
        Self::DIRECT_MEMORY_ACCESS_REGION_BYTES.div_ceil(PAGE);

    /// Receive buffer `index`'s offset. `index` is reduced modulo the ring so no input leaves the
    /// region.
    pub(crate) const fn receive_buffer(index: u16) -> u64 {
        let () = Self::RINGS_FIT_THEIR_PAGES;
        RECEIVE_BUFFERS + (index % RECEIVE_RING_ENTRIES) as u64 * BUFFER_BYTES
    }
    /// Transmit buffer `index`'s offset, reduced the same way.
    pub(crate) const fn transmit_buffer(index: u16) -> u64 {
        Self::TRANSMIT_BUFFERS + (index % TRANSMIT_RING_ENTRIES) as u64 * BUFFER_BYTES
    }
    /// Receive descriptor `index`'s offset, reduced the same way.
    pub const fn receive_descriptor(index: u16) -> u64 {
        let () = Self::RINGS_FIT_THEIR_PAGES;
        RECEIVE_RING + (index % RECEIVE_RING_ENTRIES) as u64 * DESCRIPTOR_BYTES
    }
    /// Transmit descriptor `index`'s offset, reduced the same way.
    pub const fn transmit_descriptor(index: u16) -> u64 {
        let () = Self::RINGS_FIT_THEIR_PAGES;
        TRANSMIT_RING + (index % TRANSMIT_RING_ENTRIES) as u64 * DESCRIPTOR_BYTES
    }
}

/// The first transmit buffer.
pub(crate) const TRANSMIT_BUFFERS: u64 = <DirectMemoryAccessRegionLayout>::TRANSMIT_BUFFERS;
/// The size in bytes of the `DirectMemoryAccessRegion` the controller reads and writes.
pub const DIRECT_MEMORY_ACCESS_REGION_BYTES: u64 =
    <DirectMemoryAccessRegionLayout>::DIRECT_MEMORY_ACCESS_REGION_BYTES;
// The two sums pinned to their values: two pages of rings, then sixty-four 2 KiB receive buffers
// and sixteen transmit. A region of another size is a change to the layout, made here on purpose.
const _: () = assert!(TRANSMIT_BUFFERS == 0x22000);
const _: () = assert!(DIRECT_MEMORY_ACCESS_REGION_BYTES == 0x2a000);
/// The size in pages of the `DirectMemoryAccessRegion`.
pub const DIRECT_MEMORY_ACCESS_REGION_PAGES: u64 =
    <DirectMemoryAccessRegionLayout>::DIRECT_MEMORY_ACCESS_REGION_PAGES;

/// Receive buffer `index`'s offset. `index` is reduced modulo the ring so no input leaves the
/// region.
pub(crate) const fn receive_buffer(index: u16) -> u64 {
    <DirectMemoryAccessRegionLayout>::receive_buffer(index)
}
/// Transmit buffer `index`'s offset, reduced the same way.
#[cfg(any(test, kani))]
pub(crate) const fn transmit_buffer(index: u16) -> u64 {
    <DirectMemoryAccessRegionLayout>::transmit_buffer(index)
}
/// Receive descriptor `index`'s offset.
pub const fn receive_descriptor(index: u16) -> u64 {
    <DirectMemoryAccessRegionLayout>::receive_descriptor(index)
}
/// Transmit descriptor `index`'s offset.
pub const fn transmit_descriptor(index: u16) -> u64 {
    <DirectMemoryAccessRegionLayout>::transmit_descriptor(index)
}
