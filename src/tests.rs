//! The crate's host tests, kept apart from `lib.rs` so the crate root stays an index of its
//! modules as the tests grow.

use std::vec;
use std::vec::Vec;

use super::*;
use crate::simulator::{Memory, NetworkInterfaceController};
use memory_address_kinds::VirtualDeviceAddress;

const PHYSICAL_ADDRESS: u64 = 0x4800_0000;

/// A data plane over the simulated controller's region and DMA register page, started after the
/// controller was configured for that region, as the kernel half hands it over.
fn started(
    network_interface_controller: &mut NetworkInterfaceController,
) -> DataPlane<simulator::Cpu, simulator::Channel> {
    network_interface_controller.program_rings_and_start();
    let mut data_plane = DataPlane::new(
        network_interface_controller.region(),
        network_interface_controller.channel(),
    );
    data_plane.start().unwrap();
    data_plane
}

fn frame(length: usize, seed: u8) -> Vec<u8> {
    (0..length).map(|i| seed.wrapping_add(i as u8)).collect()
}

#[test]
fn start_hands_the_device_every_receive_buffer_but_one() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    let _data_plane = started(&mut network_interface_controller);
    assert_eq!(
        network_interface_controller.receive_tail(),
        (PHYSICAL_ADDRESS + layout::receive_descriptor(RECEIVE_ENTRIES - 1)) as u32
    );
    assert_eq!(
        network_interface_controller.receive_available(),
        usize::from(RECEIVE_ENTRIES - 1)
    );
    assert!(network_interface_controller.barriers() >= 1);
}

#[test]
fn frames_arrive_in_order_through_more_than_one_lap_of_the_ring() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    let mut data_plane = started(&mut network_interface_controller);
    let mut out = vec![0u8; MAXIMUM_FRAME_BYTES];
    for k in 0..(3 * RECEIVE_ENTRIES as usize) {
        let f = frame(60 + k, k as u8);
        assert!(
            network_interface_controller.wire_in(&f),
            "the device had a buffer for frame {k}"
        );
        let n = data_plane.receive(&mut out).unwrap();
        assert_eq!(&out[..n], &f[..]);
    }
    assert_eq!(data_plane.receive(&mut out), None);
    assert_eq!(data_plane.dropped(), 0);
}

#[test]
fn a_ring_the_driver_does_not_drain_fills_to_one_short_and_then_refuses() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    let mut data_plane = started(&mut network_interface_controller);
    let accepted = (0..usize::from(RECEIVE_ENTRIES) + 4)
        .filter(|&k| network_interface_controller.wire_in(&frame(64, k as u8)))
        .count();
    assert_eq!(accepted, usize::from(RECEIVE_ENTRIES - 1));
    // Draining one makes room for exactly one more.
    let mut out = vec![0u8; MAXIMUM_FRAME_BYTES];
    assert!(data_plane.receive(&mut out).is_some());
    assert!(network_interface_controller.wire_in(&frame(64, 0xee)));
    assert!(!network_interface_controller.wire_in(&frame(64, 0xef)));
}

#[test]
fn a_bad_frame_is_dropped_and_counted_without_stalling_the_ring() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    let mut data_plane = started(&mut network_interface_controller);
    network_interface_controller.wire_in_with_error(&frame(64, 1));
    let good = frame(80, 9);
    network_interface_controller.wire_in(&good);
    let mut out = vec![0u8; MAXIMUM_FRAME_BYTES];
    let n = data_plane.receive(&mut out).unwrap();
    assert_eq!(&out[..n], &good[..]);
    assert_eq!(data_plane.dropped(), 1);
}

/// A ring full of error frames is consumed in one call that returns `None`, counts every frame,
/// and leaves the ring able to take the next good one.
#[test]
fn a_ring_full_of_error_frames_is_consumed_in_one_call_and_the_next_good_frame_arrives() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    let mut data_plane = started(&mut network_interface_controller);
    let mut out = vec![0u8; MAXIMUM_FRAME_BYTES];
    for k in 0..usize::from(RECEIVE_ENTRIES - 1) {
        assert!(network_interface_controller.wire_in_with_error(&frame(64, k as u8)));
    }
    assert_eq!(data_plane.receive(&mut out), None);
    assert_eq!(data_plane.dropped(), u32::from(RECEIVE_ENTRIES - 1));
    let good = frame(90, 3);
    assert!(network_interface_controller.wire_in(&good));
    let n = data_plane.receive(&mut out).unwrap();
    assert_eq!(&out[..n], &good[..]);
}

/// A region whose device writes an error frame back into every receive descriptor the moment the
/// driver reposts it, the storm `receive`'s budget exists for. It gives out at most
/// `write_backs_left` error frames, so a `receive` without a budget ends too, with a count the
/// test refuses, rather than hanging.
struct ErrorFrameStorm {
    bytes: Vec<u8>,
    write_backs_left: usize,
}

impl ErrorFrameStorm {
    const ERROR_FRAME_WORD_3: u32 = RECEIVE_DESCRIPTOR_WORD_3_FIRST_DESCRIPTOR
        | RECEIVE_DESCRIPTOR_WORD_3_LAST_DESCRIPTOR
        | RECEIVE_DESCRIPTOR_WORD_3_ERROR_SUMMARY
        | 64;

    fn new(write_backs: usize) -> ErrorFrameStorm {
        let mut storm = ErrorFrameStorm {
            bytes: vec![0; layout::DIRECT_MEMORY_ACCESS_REGION_BYTES as usize],
            write_backs_left: write_backs,
        };
        for index in 0..RECEIVE_ENTRIES {
            storm.write_back_error_frame(layout::receive_descriptor(index) + 8);
        }
        storm
    }

    fn is_receive_word_2_and_3(offset: u64) -> bool {
        offset < u64::from(RECEIVE_ENTRIES) * DESCRIPTOR_BYTES && offset % DESCRIPTOR_BYTES == 8
    }

    fn write_back_error_frame(&mut self, offset: u64) -> bool {
        if self.write_backs_left == 0 {
            return false;
        }
        self.write_backs_left -= 1;
        let words_2_and_3 = u64::from(Self::ERROR_FRAME_WORD_3) << 32;
        self.bytes[offset as usize..offset as usize + 8]
            .copy_from_slice(&words_2_and_3.to_le_bytes());
        true
    }
}

// SAFETY: no device reads or writes this vector: the storm is the device, and it acts only inside
// these methods, so nothing else touches the memory, which lives as long as the value.
#[allow(unsafe_code)]
unsafe impl DirectMemoryAccessRegion for ErrorFrameStorm {
    fn direct_memory_access_bus_address(&self) -> VirtualDeviceAddress {
        VirtualDeviceAddress::new(PHYSICAL_ADDRESS)
    }

    fn read_u64(&self, offset: u64) -> u64 {
        let at = offset as usize;
        u64::from_le_bytes(self.bytes[at..at + 8].try_into().unwrap())
    }

    fn write_u64(&mut self, offset: u64, value: u64) {
        if Self::is_receive_word_2_and_3(offset) && self.write_back_error_frame(offset) {
            return;
        }
        let at = offset as usize;
        self.bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }

    fn read_bytes(&self, offset: u64, out: &mut [u8]) {
        let at = offset as usize;
        out.copy_from_slice(&self.bytes[at..at + out.len()]);
    }

    fn write_bytes(&mut self, offset: u64, source: &[u8]) {
        let at = offset as usize;
        self.bytes[at..at + source.len()].copy_from_slice(source);
    }
}

struct NoTails;

impl Tails for NoTails {
    fn set_receive_tail(&mut self, _tail_pointer_low_bits: u32) {}
    fn set_transmit_tail(&mut self, _tail_pointer_low_bits: u32) {}
    fn barrier(&mut self) {}
}

/// A device that refills the ring with error frames as fast as `receive` reposts it makes one call
/// return `None` after consuming exactly `RECEIVE_ENTRIES` descriptors, so the caller gets control
/// back; the next call takes the next budget.
#[test]
fn an_error_frame_storm_ends_one_receive_call_at_its_budget() {
    let entries = usize::from(RECEIVE_ENTRIES);
    let mut storm = ErrorFrameStorm::new(4 * entries);
    let mut rings = data_plane::Rings::<RECEIVE_ENTRIES, TRANSMIT_ENTRIES>::new();
    let mut out = vec![0u8; MAXIMUM_FRAME_BYTES];
    assert_eq!(rings.receive(&mut storm, &mut NoTails, &mut out), None);
    assert_eq!(rings.dropped, u32::from(RECEIVE_ENTRIES));
    assert_eq!(rings.receive(&mut storm, &mut NoTails, &mut out), None);
    assert_eq!(rings.dropped, 2 * u32::from(RECEIVE_ENTRIES));
}

#[test]
fn transmitted_frames_leave_in_order_and_the_ring_is_reclaimed() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    let mut data_plane = started(&mut network_interface_controller);
    let mut sent = Vec::new();
    for k in 0..(3 * TRANSMIT_ENTRIES as usize) {
        let f = frame(42 + k, k as u8);
        data_plane.transmit(&f).unwrap();
        sent.push(f);
        network_interface_controller.step();
    }
    assert_eq!(network_interface_controller.wire_out(), sent);
}

#[test]
fn a_full_transmit_ring_refuses_rather_than_overwriting_an_owned_descriptor() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    let mut data_plane = started(&mut network_interface_controller);
    for k in 0..usize::from(TRANSMIT_ENTRIES - 1) {
        data_plane.transmit(&frame(60, k as u8)).unwrap();
    }
    assert_eq!(data_plane.transmit(&frame(60, 0)), Err(TransmitError::Full));
    network_interface_controller.step();
    assert!(data_plane.can_transmit());
    assert_eq!(
        network_interface_controller.wire_out().len(),
        usize::from(TRANSMIT_ENTRIES - 1)
    );
}

/// Reclaiming moves the clean cursor one slot per sent frame, so after a sent frame is taken back
/// the ring again holds exactly one fewer frame than it has descriptors, and says it is full at
/// that count and not one later.
#[test]
fn after_a_reclaim_the_ring_is_full_at_one_fewer_than_its_descriptors() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    let mut data_plane = started(&mut network_interface_controller);
    data_plane.transmit(&frame(60, 0)).unwrap();
    network_interface_controller.step();
    assert_eq!(network_interface_controller.wire_out().len(), 1);
    for k in 1..usize::from(TRANSMIT_ENTRIES) {
        data_plane.transmit(&frame(60, k as u8)).unwrap();
    }
    assert!(!data_plane.can_transmit());
    assert_eq!(data_plane.transmit(&frame(60, 0)), Err(TransmitError::Full));
}

#[test]
fn a_frame_of_no_length_or_too_much_is_refused() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    let mut data_plane = started(&mut network_interface_controller);
    assert_eq!(data_plane.transmit(&[]), Err(TransmitError::BadLength));
    assert_eq!(
        data_plane.transmit(&[0; MAXIMUM_FRAME_BYTES + 1]),
        Err(TransmitError::BadLength)
    );
}

#[test]
fn the_verdict_strips_the_crc_and_refuses_what_the_device_could_not_mean() {
    let ok = RECEIVE_DESCRIPTOR_WORD_3_FIRST_DESCRIPTOR | RECEIVE_DESCRIPTOR_WORD_3_LAST_DESCRIPTOR;
    assert_eq!(
        receive_verdict(ok | 64, MAXIMUM_FRAME_BYTES),
        ReceiveVerdict::Frame(60)
    );
    assert_eq!(
        receive_verdict(ok | 1518, MAXIMUM_FRAME_BYTES),
        ReceiveVerdict::Frame(1514)
    );
    assert_eq!(
        receive_verdict(ok | 1519, MAXIMUM_FRAME_BYTES),
        ReceiveVerdict::Drop
    );
    assert_eq!(
        receive_verdict(ok | 3, MAXIMUM_FRAME_BYTES),
        ReceiveVerdict::Drop
    );
    assert_eq!(receive_verdict(ok | 64, 59), ReceiveVerdict::NoRoom);
    assert_eq!(receive_verdict(ok | 1519, 59), ReceiveVerdict::Drop);
    assert_eq!(
        receive_verdict(
            RECEIVE_DESCRIPTOR_WORD_3_FIRST_DESCRIPTOR | 64,
            MAXIMUM_FRAME_BYTES
        ),
        ReceiveVerdict::Drop
    );
    assert_eq!(
        receive_verdict(
            ok | RECEIVE_DESCRIPTOR_WORD_3_ERROR_SUMMARY | 64,
            MAXIMUM_FRAME_BYTES
        ),
        ReceiveVerdict::Drop
    );
    assert_eq!(
        receive_verdict(
            ok | RECEIVE_DESCRIPTOR_WORD_3_CONTEXT_DESCRIPTOR | 64,
            MAXIMUM_FRAME_BYTES
        ),
        ReceiveVerdict::Drop
    );
}

#[test]
fn descriptor_words_put_ownership_in_the_high_word_of_the_second_store() {
    let [a, b] = receive_descriptor_words(0x1_2345_6000);
    assert_eq!(a, 0x1_2345_6000);
    assert_eq!(
        (b >> 32) as u32,
        RECEIVE_DESCRIPTOR_WORD_3_OWNED_BY_DEVICE
            | RECEIVE_DESCRIPTOR_WORD_3_INTERRUPT_ON_COMPLETION
            | RECEIVE_DESCRIPTOR_WORD_3_BUFFER_1_PHYSICAL_ADDRESS_VALID
    );
    let [a, b] = transmit_descriptor_words(0x4000_0800, 60);
    assert_eq!(a, 0x4000_0800);
    assert_eq!(
        b as u32,
        60 | TRANSMIT_DESCRIPTOR_WORD_2_INTERRUPT_ON_COMPLETION
    );
    assert_eq!(
        (b >> 32) as u32,
        TRANSMIT_DESCRIPTOR_WORD_3_OWNED_BY_DEVICE
            | TRANSMIT_DESCRIPTOR_WORD_3_FIRST_SEGMENT
            | TRANSMIT_DESCRIPTOR_WORD_3_LAST_SEGMENT
            | 60
    );
}

/// **The region's layout, in bytes**: two pages of rings, sixty-four receive buffers, sixteen
/// transmit buffers. The kernel half allocates `layout::DIRECT_MEMORY_ACCESS_REGION_PAGES` from this, so a slip here maps a
/// region too small for the buffers the rings point at.
#[test]
fn the_region_is_two_ring_pages_then_the_buffers() {
    assert_eq!(layout::RECEIVE_BUFFERS, 0x2000);
    assert_eq!(layout::TRANSMIT_BUFFERS, 0x2_2000);
    assert_eq!(layout::DIRECT_MEMORY_ACCESS_REGION_BYTES, 0x2_a000);
    assert_eq!(layout::receive_buffer(1), 0x2800);
    assert_eq!(
        layout::receive_buffer(RECEIVE_ENTRIES + 1),
        0x2800,
        "reduced mod the ring"
    );
    assert_eq!(layout::transmit_buffer(1), 0x2_2800);
    assert_eq!(
        layout::transmit_buffer(TRANSMIT_ENTRIES + 1),
        0x2_2800,
        "reduced mod the ring"
    );
}

/// The descriptor bits as OpenBSD's `dwqereg.h` places them, written out: the driver and the simulated
/// device both read these names, so only a literal tells a misplaced bit from a right one.
#[test]
fn the_descriptor_bits_are_where_the_databook_puts_them() {
    assert_eq!(
        [
            RECEIVE_DESCRIPTOR_WORD_3_OWNED_BY_DEVICE,
            RECEIVE_DESCRIPTOR_WORD_3_INTERRUPT_ON_COMPLETION,
            RECEIVE_DESCRIPTOR_WORD_3_BUFFER_1_PHYSICAL_ADDRESS_VALID,
            RECEIVE_DESCRIPTOR_WORD_3_CONTEXT_DESCRIPTOR,
            RECEIVE_DESCRIPTOR_WORD_3_FIRST_DESCRIPTOR,
            RECEIVE_DESCRIPTOR_WORD_3_LAST_DESCRIPTOR,
            RECEIVE_DESCRIPTOR_WORD_3_ERROR_SUMMARY
        ],
        [
            1 << 31,
            0x4000_0000,
            0x0100_0000,
            0x4000_0000,
            0x2000_0000,
            0x1000_0000,
            0x8000
        ]
    );
    assert_eq!(
        [
            TRANSMIT_DESCRIPTOR_WORD_2_INTERRUPT_ON_COMPLETION,
            TRANSMIT_DESCRIPTOR_WORD_3_FIRST_SEGMENT,
            TRANSMIT_DESCRIPTOR_WORD_3_LAST_SEGMENT,
            TRANSMIT_DESCRIPTOR_WORD_3_OWNED_BY_DEVICE,
            TRANSMIT_DESCRIPTOR_WORD_3_ERROR_SUMMARY
        ],
        [0x8000_0000, 0x2000_0000, 0x1000_0000, 0x8000_0000, 0x8000]
    );
}

/// The held-back slot is truly held back: descriptor 63 is not the device's after `start`.
/// The tail alone would not show it, since the simulated device stops at the tail either way.
/// And a transmit ring a previous run left owned is cleared whole, so the first reclaim does
/// not wait on a frame nobody queued.
#[test]
fn start_holds_the_last_receive_slot_back_and_clears_a_stale_transmit_ring() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    network_interface_controller.with(|r, _| {
        for i in 0..TRANSMIT_ENTRIES {
            r.write_u64(layout::transmit_descriptor(i), u64::MAX);
            r.write_u64(layout::transmit_descriptor(i) + 8, u64::MAX);
        }
    });
    let _data_plane = started(&mut network_interface_controller);
    network_interface_controller.with(|r, _| {
        assert_eq!(
            r.read_u64(layout::receive_descriptor(RECEIVE_ENTRIES - 1) + 8),
            0
        );
        assert_ne!(
            r.read_u64(layout::receive_descriptor(RECEIVE_ENTRIES - 2) + 8),
            0
        );
        for i in 0..TRANSMIT_ENTRIES {
            assert_eq!(r.read_u64(layout::transmit_descriptor(i)), 0, "{i}");
            assert_eq!(r.read_u64(layout::transmit_descriptor(i) + 8), 0, "{i}");
        }
    });
}

/// The receive cursor counts frames taken and wraps with the ring, so it always names a slot.
#[test]
fn the_receive_cursor_names_the_next_slot_and_wraps() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    let mut data_plane = started(&mut network_interface_controller);
    let mut out = vec![0u8; MAXIMUM_FRAME_BYTES];
    for k in 1..=usize::from(RECEIVE_ENTRIES) + 2 {
        assert!(network_interface_controller.wire_in(&frame(64, k as u8)));
        data_plane.receive(&mut out).unwrap();
        assert_eq!(
            usize::from(data_plane.receive_cursor()),
            k % usize::from(RECEIVE_ENTRIES)
        );
    }
}

/// A frame of exactly the largest size is carried, and `can_transmit` tells a ring with room
/// from a full one before anything is refused.
#[test]
fn the_largest_frame_is_sent_and_a_full_ring_says_so_in_advance() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    let mut data_plane = started(&mut network_interface_controller);
    assert!(data_plane.can_transmit());
    data_plane.transmit(&frame(MAXIMUM_FRAME_BYTES, 1)).unwrap();
    for k in 1..usize::from(TRANSMIT_ENTRIES - 1) {
        assert!(data_plane.can_transmit(), "{k}");
        data_plane.transmit(&frame(60, k as u8)).unwrap();
    }
    assert!(!data_plane.can_transmit());
    network_interface_controller.step();
    assert!(data_plane.can_transmit());
    assert_eq!(
        network_interface_controller.wire_out()[0].len(),
        MAXIMUM_FRAME_BYTES
    );
}

/// A data plane started a second time, after the controller was stopped, reset and programmed
/// again, picks up at slot 0 with the device and not where the first run's cursors stopped.
#[test]
fn a_second_start_after_a_reset_receives_and_transmits_from_slot_0() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    let mut data_plane = started(&mut network_interface_controller);
    let mut out = vec![0u8; MAXIMUM_FRAME_BYTES];
    for k in 0..3u8 {
        assert!(network_interface_controller.wire_in(&frame(64, k)));
        data_plane.receive(&mut out).unwrap();
        data_plane.transmit(&frame(60, k)).unwrap();
    }
    assert_ne!(data_plane.receive_cursor(), 0);
    network_interface_controller::stop(&mut network_interface_controller).unwrap();
    network_interface_controller::soft_reset(&mut network_interface_controller).unwrap();
    network_interface_controller.program_rings_and_start();
    data_plane.start().unwrap();
    assert_eq!(data_plane.receive_cursor(), 0);
    let good = frame(70, 0x40);
    assert!(network_interface_controller.wire_in(&good));
    let n = data_plane.receive(&mut out).unwrap();
    assert_eq!(&out[..n], &good[..]);
    let sent_before = network_interface_controller.wire_out().len();
    data_plane.transmit(&frame(61, 0x50)).unwrap();
    network_interface_controller.step();
    let sent = network_interface_controller.wire_out();
    assert_eq!(sent.len(), sent_before + 1);
    assert_eq!(sent[sent_before], frame(61, 0x50));
}

/// `is_frame_waiting` says what the next `receive` will find without taking it: nothing after
/// start, then a frame, then nothing once the frame is taken; an error frame counts as waiting.
#[test]
fn is_frame_waiting_reads_the_next_descriptor_and_takes_nothing() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    let mut data_plane = started(&mut network_interface_controller);
    let mut out = vec![0u8; MAXIMUM_FRAME_BYTES];
    assert!(!data_plane.is_frame_waiting());
    let good = frame(64, 7);
    assert!(network_interface_controller.wire_in(&good));
    assert!(data_plane.is_frame_waiting());
    assert!(data_plane.is_frame_waiting());
    let n = data_plane.receive(&mut out).unwrap();
    assert_eq!(&out[..n], &good[..]);
    assert!(!data_plane.is_frame_waiting());
    assert!(network_interface_controller.wire_in_with_error(&frame(64, 8)));
    assert!(data_plane.is_frame_waiting());
}

/// A frame longer than the room the caller offers is dropped and counted apart from bad frames,
/// as `receive` says, so the caller can tell its short buffer from a bad frame.
#[test]
fn a_frame_longer_than_the_offered_room_is_dropped_and_counted_apart() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    let mut data_plane = started(&mut network_interface_controller);
    let mut short = vec![0u8; 64];
    assert!(network_interface_controller.wire_in(&frame(100, 1)));
    assert_eq!(data_plane.receive(&mut short), None);
    assert_eq!(data_plane.dropped(), 1);
    assert_eq!(data_plane.dropped_for_lack_of_room(), 1);
    assert!(network_interface_controller.wire_in_with_error(&frame(64, 2)));
    assert_eq!(data_plane.receive(&mut short), None);
    assert_eq!(data_plane.dropped(), 2);
    assert_eq!(data_plane.dropped_for_lack_of_room(), 1);
    let good = frame(60, 3);
    assert!(network_interface_controller.wire_in(&good));
    let n = data_plane.receive(&mut short).unwrap();
    assert_eq!(&short[..n], &good[..]);
    assert_eq!(data_plane.dropped_for_lack_of_room(), 1);
    for seed in 4..6 {
        assert!(network_interface_controller.wire_in(&frame(200, seed)));
        assert_eq!(data_plane.receive(&mut short), None);
    }
    assert_eq!(data_plane.dropped(), 4);
    assert_eq!(data_plane.dropped_for_lack_of_room(), 3);
}

/// The three answers `receive_verdict` gives: a frame with the CRC stripped, a descriptor the
/// device still owns, and a length it could not have meant.
#[test]
fn receive_verdict_strips_the_crc_waits_for_the_device_and_drops_a_length_it_could_not_mean() {
    let whole =
        RECEIVE_DESCRIPTOR_WORD_3_FIRST_DESCRIPTOR | RECEIVE_DESCRIPTOR_WORD_3_LAST_DESCRIPTOR;
    // 64 bytes on the wire is 60 of frame and 4 of CRC, which the driver strips.
    assert_eq!(receive_verdict(whole | 64, 1514), ReceiveVerdict::Frame(60));
    assert_eq!(
        receive_verdict(RECEIVE_DESCRIPTOR_WORD_3_OWNED_BY_DEVICE | whole | 64, 1514),
        ReceiveVerdict::NotYet
    );
    assert_eq!(receive_verdict(whole | 0x7fff, 1514), ReceiveVerdict::Drop);
}

/// Each speed answers its rate in megabits per second, and a link holds the speed and duplex it
/// was made with.
#[test]
fn a_link_holds_its_speed_and_duplex_and_each_speed_answers_its_rate() {
    use crate::link::{Link, LinkSpeed};
    assert_eq!(LinkSpeed::TenMegabitsPerSecond.megabits_per_second(), 10);
    assert_eq!(
        LinkSpeed::HundredMegabitsPerSecond.megabits_per_second(),
        100
    );
    assert_eq!(LinkSpeed::OneGigabitPerSecond.megabits_per_second(), 1000);
    let half = Link::new(LinkSpeed::HundredMegabitsPerSecond, false);
    assert_eq!(half.speed, LinkSpeed::HundredMegabitsPerSecond);
    assert!(!half.full_duplex);
    let full = Link::new(LinkSpeed::OneGigabitPerSecond, true);
    assert_eq!(full.speed, LinkSpeed::OneGigabitPerSecond);
    assert!(full.full_duplex);
    assert_ne!(half, full);
}

/// Both channels' start bits.
fn channels_started(network_interface_controller: &NetworkInterfaceController) -> (bool, bool) {
    (
        network_interface_controller.register(registers::CHANNEL_TRANSMIT_CONTROL_REGISTER)
            & registers::CHANNEL_TRANSMIT_CONTROL_START_TRANSMISSION
            != 0,
        network_interface_controller.register(registers::CHANNEL_RECEIVE_CONTROL_REGISTER)
            & registers::CHANNEL_RECEIVE_CONTROL_START_RECEIVE
            != 0,
    )
}

/// Each ring's tail equals its base: the device owns no descriptor in either ring.
fn rings_are_empty(network_interface_controller: &NetworkInterfaceController) -> bool {
    let n = network_interface_controller;
    n.register(registers::CHANNEL_TRANSMIT_DESCRIPTOR_TAIL_POINTER_REGISTER)
        == n.register(
            registers::CHANNEL_TRANSMIT_DESCRIPTOR_LIST_BASE_PHYSICAL_ADDRESS_LOW_REGISTER,
        )
        && n.register(registers::CHANNEL_RECEIVE_DESCRIPTOR_TAIL_POINTER_REGISTER)
            == n.register(
                registers::CHANNEL_RECEIVE_DESCRIPTOR_LIST_BASE_PHYSICAL_ADDRESS_LOW_REGISTER,
            )
}

/// Dropping a started data plane stops both channels before it lets the region go, and leaves
/// both rings empty, so a device restarted on those registers finds nothing to fetch.
#[test]
fn dropping_a_started_data_plane_stops_the_device_before_releasing_the_region() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    let mut data_plane = started(&mut network_interface_controller);
    data_plane.transmit(&frame(60, 1)).unwrap();
    assert_eq!(
        channels_started(&network_interface_controller),
        (true, true)
    );
    assert!(!rings_are_empty(&network_interface_controller));
    assert_eq!(network_interface_controller.region_handles(), 2);
    drop(data_plane);
    assert_eq!(
        channels_started(&network_interface_controller),
        (false, false)
    );
    assert!(rings_are_empty(&network_interface_controller));
    assert_eq!(network_interface_controller.region_handles(), 1);
}

/// A channel that never reports itself stopped makes the drop leak the region rather than
/// release memory the device may still write.
#[test]
fn a_device_that_does_not_stop_makes_the_drop_leak_the_region() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    let data_plane = started(&mut network_interface_controller);
    network_interface_controller.ignore_stops();
    drop(data_plane);
    assert_eq!(network_interface_controller.region_handles(), 2);
    #[cfg(miri)]
    network_interface_controller.release_leaked_handles(1, 1);
}

/// `stop` hands the region and the channel back with both channels stopped and the rings empty.
#[test]
fn stop_returns_the_region_and_channel_with_the_device_stopped() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    let data_plane = started(&mut network_interface_controller);
    let (region, channel) = data_plane.stop().ok().unwrap();
    assert_eq!(
        channels_started(&network_interface_controller),
        (false, false)
    );
    assert!(rings_are_empty(&network_interface_controller));
    assert_eq!(
        region.direct_memory_access_bus_address(),
        VirtualDeviceAddress::new(PHYSICAL_ADDRESS)
    );
    // The parts start again as a new data plane.
    network_interface_controller.program_rings_and_start();
    let mut data_plane = DataPlane::new(region, channel);
    data_plane.start().unwrap();
    data_plane.transmit(&frame(60, 2)).unwrap();
    network_interface_controller.step();
    assert_eq!(network_interface_controller.wire_out(), vec![frame(60, 2)]);
}

/// A `stop` that cannot stop the device gives the registers back in a `StopError` and leaks the
/// region, which the device may still write: its handle is never released.
#[test]
fn a_stop_that_times_out_gives_the_registers_back_and_leaks_the_region() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    let data_plane = started(&mut network_interface_controller);
    network_interface_controller.ignore_stops();
    let stop_error = data_plane.stop().err().unwrap();
    assert_eq!(network_interface_controller.region_handles(), 2);
    assert_eq!(
        std::format!("{stop_error}"),
        "a DMA channel was still running when the stop limit ran out"
    );
    assert_eq!(std::format!("{stop_error:?}"), "StopError { .. }");
    let _: &dyn core::error::Error = &stop_error;
    let mut registers = stop_error.into_inner();
    assert_eq!(network_interface_controller.region_handles(), 2);
    // The registers are the data plane's, with both start bits cleared by the stop.
    assert_eq!(
        registers.read(registers::CHANNEL_RECEIVE_CONTROL_REGISTER)
            & registers::CHANNEL_RECEIVE_CONTROL_START_RECEIVE,
        0
    );
    drop(registers);
    #[cfg(miri)]
    network_interface_controller.release_leaked_handles(1, 0);
}

/// `StopError` is an error for a register type that is neither `Debug` nor `Clone`.
#[test]
fn a_stop_error_is_an_error_for_any_registers() {
    struct Bare;
    let error = StopError { registers: Bare };
    let _: &dyn core::error::Error = &error;
    let _ = std::format!("{error} {error:?}");
}

/// Registers that name another region refuse the start and leave the device alone: the data
/// plane writes nothing, and its drop writes nothing either.
#[test]
fn a_start_over_rings_elsewhere_is_refused_and_touches_nothing() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    network_interface_controller.program_rings_and_start();
    network_interface_controller.set_register(
        registers::CHANNEL_RECEIVE_DESCRIPTOR_LIST_BASE_PHYSICAL_ADDRESS_LOW_REGISTER,
        0x1000,
    );
    let receive_tail = network_interface_controller.receive_tail();
    let mut data_plane = DataPlane::new(
        network_interface_controller.region(),
        network_interface_controller.channel(),
    );
    assert_eq!(data_plane.start(), Err(StartError::RingsElsewhere));
    assert_eq!(
        data_plane.transmit(&frame(60, 4)),
        Err(TransmitError::NotStarted)
    );
    let mut out = vec![0u8; MAXIMUM_FRAME_BYTES];
    assert_eq!(data_plane.receive(&mut out), None);
    assert!(!data_plane.is_frame_waiting());
    assert!(!data_plane.can_transmit());
    drop(data_plane);
    assert_eq!(
        channels_started(&network_interface_controller),
        (true, true)
    );
    assert_eq!(network_interface_controller.receive_tail(), receive_tail);
    assert_eq!(network_interface_controller.region_handles(), 1);
}

/// A device that will not stop refuses the start, and the drop then leaks the region, since the
/// start had found the registers naming it.
#[test]
fn a_start_on_a_device_that_will_not_stop_is_refused_and_the_region_is_kept() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    network_interface_controller.program_rings_and_start();
    network_interface_controller.ignore_stops();
    let mut data_plane = DataPlane::new(
        network_interface_controller.region(),
        network_interface_controller.channel(),
    );
    assert_eq!(data_plane.start(), Err(StartError::DidNotStop));
    assert_eq!(
        data_plane.transmit(&frame(60, 5)),
        Err(TransmitError::NotStarted)
    );
    drop(data_plane);
    assert_eq!(network_interface_controller.region_handles(), 2);
    #[cfg(miri)]
    network_interface_controller.release_leaked_handles(1, 1);
}

/// A data plane that never started gives its parts straight back and its drop writes nothing.
#[test]
fn a_data_plane_never_started_stops_at_once() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    network_interface_controller.program_rings_and_start();
    network_interface_controller.ignore_stops();
    let data_plane = DataPlane::new(
        network_interface_controller.region(),
        network_interface_controller.channel(),
    );
    assert!(data_plane.stop().is_ok());
    assert_eq!(
        channels_started(&network_interface_controller),
        (true, true)
    );
    assert_eq!(network_interface_controller.region_handles(), 1);
}

/// A controller configured and never started has nothing to stop: the start does not wait for
/// channels that were not running, so it succeeds even on a device that never reports a stop.
#[test]
fn a_start_on_channels_never_started_does_not_wait_for_them_to_stop() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    network_interface_controller.program_rings();
    network_interface_controller.ignore_stops();
    let mut data_plane = DataPlane::new(
        network_interface_controller.region(),
        network_interface_controller.channel(),
    );
    assert_eq!(data_plane.start(), Ok(()));
    assert_eq!(
        channels_started(&network_interface_controller),
        (true, true)
    );
    drop(data_plane);
    #[cfg(miri)]
    network_interface_controller.release_leaked_handles(1, 1);
}

/// A channel that takes a few looks to report itself stopped is waited for, not refused.
#[test]
fn a_channel_slow_to_stop_is_waited_for() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    network_interface_controller.program_rings_and_start();
    network_interface_controller.set_stop_reads(5);
    let mut data_plane = DataPlane::new(
        network_interface_controller.region(),
        network_interface_controller.channel(),
    );
    assert_eq!(data_plane.start(), Ok(()));
    drop(data_plane);
    assert_eq!(
        channels_started(&network_interface_controller),
        (false, false)
    );
    assert_eq!(network_interface_controller.region_handles(), 1);
}

/// A channel that did not stop stays awaited even after something sets its start bit again: the
/// next start waits for it as both a channel to stop now and one that never stopped.
#[test]
fn a_channel_restarted_after_a_failed_stop_is_still_awaited() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    network_interface_controller.program_rings_and_start();
    network_interface_controller.ignore_stops();
    let mut data_plane = DataPlane::new(
        network_interface_controller.region(),
        network_interface_controller.channel(),
    );
    assert_eq!(data_plane.start(), Err(StartError::DidNotStop));
    for (control, start) in [
        (
            registers::CHANNEL_TRANSMIT_CONTROL_REGISTER,
            registers::CHANNEL_TRANSMIT_CONTROL_START_TRANSMISSION,
        ),
        (
            registers::CHANNEL_RECEIVE_CONTROL_REGISTER,
            registers::CHANNEL_RECEIVE_CONTROL_START_RECEIVE,
        ),
    ] {
        let value = network_interface_controller.register(control);
        network_interface_controller.set_register(control, value | start);
    }
    assert_eq!(data_plane.start(), Err(StartError::DidNotStop));
    drop(data_plane);
    #[cfg(miri)]
    network_interface_controller.release_leaked_handles(1, 1);
}

/// Ring registers that differ from the region only in their high words still name other
/// memory, and the start refuses them.
#[test]
fn a_start_over_rings_elsewhere_in_the_high_word_is_refused() {
    for high in [
        registers::CHANNEL_TRANSMIT_DESCRIPTOR_LIST_BASE_PHYSICAL_ADDRESS_HIGH_REGISTER,
        registers::CHANNEL_RECEIVE_DESCRIPTOR_LIST_BASE_PHYSICAL_ADDRESS_HIGH_REGISTER,
    ] {
        let mut network_interface_controller =
            NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
        network_interface_controller.program_rings_and_start();
        network_interface_controller.set_register(high, 1);
        let mut data_plane = DataPlane::new(
            network_interface_controller.region(),
            network_interface_controller.channel(),
        );
        assert_eq!(data_plane.start(), Err(StartError::RingsElsewhere));
    }
}

/// A receive channel that will not stop refuses the start even when the transmit channel was
/// not running: each channel is waited for on its own.
#[test]
fn a_receive_channel_that_will_not_stop_refuses_the_start_alone() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    network_interface_controller.program_rings_and_start();
    network_interface_controller.ignore_stops();
    let transmit =
        network_interface_controller.register(registers::CHANNEL_TRANSMIT_CONTROL_REGISTER);
    network_interface_controller.set_register(
        registers::CHANNEL_TRANSMIT_CONTROL_REGISTER,
        transmit & !registers::CHANNEL_TRANSMIT_CONTROL_START_TRANSMISSION,
    );
    let mut data_plane = DataPlane::new(
        network_interface_controller.region(),
        network_interface_controller.channel(),
    );
    assert_eq!(data_plane.start(), Err(StartError::DidNotStop));
    drop(data_plane);
    #[cfg(miri)]
    network_interface_controller.release_leaked_handles(1, 1);
}

/// Every error message of the crate, each in lower case with no closing period, and none repeated,
/// so each variant says which failure it is.
#[test]
fn every_error_says_its_own_failure_in_lower_case() {
    use std::string::{String, ToString};
    let timeout = management_data_io::Error::Timeout {
        physical_layer_device_bus_address: 3,
        register: 17,
    };
    let messages: Vec<String> = vec![
        bring_up::Error::Silent {
            version: 0xffff_ffff,
        }
        .to_string(),
        bring_up::Error::NoStationAddress.to_string(),
        bring_up::Error::ManagementDataIo(timeout).to_string(),
        bring_up::Error::UnknownPhysicalLayerDevice { id: 0x4f51_e91b }.to_string(),
        bring_up::Error::Controller(network_interface_controller::Error::ResetTimeout).to_string(),
        bring_up::Error::NotCoherent {
            verdict: cache_coherence::Verdict::Coherent,
        }
        .to_string(),
        bring_up::Error::NotCoherent {
            verdict: cache_coherence::Verdict::DeviceCannotSeeCpuWrites,
        }
        .to_string(),
        bring_up::Error::NotCoherent {
            verdict: cache_coherence::Verdict::CpuCannotSeeDeviceWrites,
        }
        .to_string(),
        bring_up::Error::NotCoherent {
            verdict: cache_coherence::Verdict::ReceivedPayloadStale,
        }
        .to_string(),
        bring_up::Error::NotCoherent {
            verdict: cache_coherence::Verdict::TransmittedPayloadStale,
        }
        .to_string(),
        bring_up::Error::NotCoherent {
            verdict: cache_coherence::Verdict::BusError,
        }
        .to_string(),
        bring_up::Error::NotCoherent {
            verdict: cache_coherence::Verdict::Inconclusive,
        }
        .to_string(),
        network_interface_controller::Error::ResetTimeout.to_string(),
        network_interface_controller::Error::RegionOutOfReach {
            direct_memory_access_physical_address_bits: 40,
        }
        .to_string(),
        network_interface_controller::Error::FlushTimeout.to_string(),
        timeout.to_string(),
        TransmitError::BadLength.to_string(),
        TransmitError::Full.to_string(),
        TransmitError::NotStarted.to_string(),
        StartError::RingsElsewhere.to_string(),
        StartError::DidNotStop.to_string(),
    ];
    for message in &messages {
        assert!(!message.is_empty());
        assert!(!message.ends_with('.'), "{message}");
        assert!(message.starts_with(|c: char| c.is_lowercase()), "{message}");
    }
    for (index, message) in messages.iter().enumerate() {
        assert!(!messages[index + 1..].contains(message), "{message}");
    }
    assert!(messages[0].contains("0xffffffff"));
    assert!(messages[3].contains("0x4f51e91b"));
    assert!(messages[13].contains("40-bit"));
    assert!(messages[15].contains("register 17") && messages[15].contains("bus address 3"));
}

/// The bring-up's error hands its wrapped error to `source` and leaves it out of its own message;
/// the errors that wrap nothing have no source.
#[test]
fn the_bring_up_error_returns_what_it_wraps_from_source() {
    use core::error::Error as _;
    use std::string::ToString;
    let timeout = management_data_io::Error::Timeout {
        physical_layer_device_bus_address: 3,
        register: 17,
    };
    let wrapped = bring_up::Error::ManagementDataIo(timeout);
    assert_eq!(
        wrapped.source().map(|source| source.to_string()),
        Some(timeout.to_string())
    );
    assert!(!wrapped.to_string().contains("register 17"));
    let controller = network_interface_controller::Error::FlushTimeout;
    assert_eq!(
        bring_up::Error::Controller(controller)
            .source()
            .map(|source| source.to_string()),
        Some(controller.to_string())
    );
    assert!(bring_up::Error::NoStationAddress.source().is_none());
    assert!(
        bring_up::Error::NotCoherent {
            verdict: cache_coherence::Verdict::BusError
        }
        .source()
        .is_none()
    );
}

/// A data plane of `RECEIVE_RING_ENTRIES` and `TRANSMIT_RING_ENTRIES` descriptors over the
/// simulated controller, configured and started for those sizes.
fn started_with<const RECEIVE_RING_ENTRIES: u16, const TRANSMIT_RING_ENTRIES: u16>(
    network_interface_controller: &mut NetworkInterfaceController,
) -> DataPlane<simulator::Cpu, simulator::Channel, RECEIVE_RING_ENTRIES, TRANSMIT_RING_ENTRIES> {
    network_interface_controller
        .program_rings_of_and_start::<RECEIVE_RING_ENTRIES, TRANSMIT_RING_ENTRIES>();
    let mut data_plane = DataPlane::with_ring_entries(
        network_interface_controller.region(),
        network_interface_controller.channel(),
    );
    data_plane.start().unwrap();
    data_plane
}

/// Rings of eight and four descriptors hand the device seven buffers, hold three frames to send,
/// and carry frames in order through more than one lap of each.
#[test]
fn rings_of_other_sizes_receive_and_transmit_through_more_than_one_lap() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    let mut data_plane = started_with::<8, 4>(&mut network_interface_controller);
    assert_eq!(network_interface_controller.receive_available(), 7);
    assert_eq!(
        network_interface_controller.receive_tail(),
        (PHYSICAL_ADDRESS + layout::DirectMemoryAccessRegionLayout::<8, 4>::receive_descriptor(7))
            as u32
    );
    let mut out = vec![0u8; MAXIMUM_FRAME_BYTES];
    for k in 0..24 {
        let f = frame(60 + k, k as u8);
        assert!(network_interface_controller.wire_in(&f), "frame {k}");
        let n = data_plane.receive(&mut out).unwrap();
        assert_eq!(&out[..n], &f[..]);
    }
    let mut sent = Vec::new();
    for k in 0..3 {
        let f = frame(60, k);
        data_plane.transmit(&f).unwrap();
        sent.push(f);
    }
    assert_eq!(data_plane.transmit(&frame(60, 9)), Err(TransmitError::Full));
    network_interface_controller.step();
    for k in 3..12 {
        let f = frame(42 + usize::from(k), k);
        data_plane.transmit(&f).unwrap();
        sent.push(f);
        network_interface_controller.step();
    }
    assert_eq!(network_interface_controller.wire_out(), sent);
}

/// The largest receive ring beside the smallest transmit ring: 255 buffers posted, one frame in
/// flight at a time.
#[test]
fn the_largest_receive_ring_and_the_smallest_transmit_ring_start_and_run() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    let mut data_plane =
        started_with::<{ layout::MAXIMUM_RING_ENTRIES }, 2>(&mut network_interface_controller);
    assert_eq!(network_interface_controller.receive_available(), 255);
    data_plane.transmit(&frame(60, 1)).unwrap();
    assert!(!data_plane.can_transmit());
    network_interface_controller.step();
    data_plane.transmit(&frame(60, 2)).unwrap();
    network_interface_controller.step();
    assert_eq!(network_interface_controller.wire_out().len(), 2);
}

/// A controller configured for the default rings refuses a data plane of other sizes, and one
/// configured for other sizes refuses the default data plane: each ring length is checked.
#[test]
fn a_start_over_rings_of_another_size_is_refused() {
    let mut network_interface_controller =
        NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
    network_interface_controller.program_rings_and_start();
    let mut receive_differs = DataPlane::<_, _, 8, { TRANSMIT_ENTRIES }>::with_ring_entries(
        network_interface_controller.region(),
        network_interface_controller.channel(),
    );
    assert_eq!(receive_differs.start(), Err(StartError::RingsElsewhere));
    drop(receive_differs);
    let mut transmit_differs = DataPlane::<_, _, { RECEIVE_ENTRIES }, 4>::with_ring_entries(
        network_interface_controller.region(),
        network_interface_controller.channel(),
    );
    assert_eq!(transmit_differs.start(), Err(StartError::RingsElsewhere));
    drop(transmit_differs);
    network_interface_controller.program_rings_of_and_start::<8, 4>();
    let mut default = DataPlane::new(
        network_interface_controller.region(),
        network_interface_controller.channel(),
    );
    assert_eq!(default.start(), Err(StartError::RingsElsewhere));
}

/// **Another layout's offsets**: the rings keep their pages, and the buffers follow them at the
/// chosen counts.
#[test]
fn another_layout_keeps_the_ring_pages_and_sizes_the_buffers() {
    type Small = layout::DirectMemoryAccessRegionLayout<8, 4>;
    assert_eq!(Small::TRANSMIT_BUFFERS, 0x6000);
    assert_eq!(Small::DIRECT_MEMORY_ACCESS_REGION_BYTES, 0x8000);
    assert_eq!(Small::DIRECT_MEMORY_ACCESS_REGION_PAGES, 8);
    assert_eq!(Small::receive_descriptor(9), 0x10, "reduced mod the ring");
    assert_eq!(
        Small::transmit_descriptor(5),
        0x1010,
        "reduced mod the ring"
    );
    assert_eq!(Small::receive_buffer(9), 0x2800, "reduced mod the ring");
    assert_eq!(Small::transmit_buffer(5), 0x6800, "reduced mod the ring");
    type Odd = layout::DirectMemoryAccessRegionLayout<3, 3>;
    assert_eq!(Odd::DIRECT_MEMORY_ACCESS_REGION_BYTES, 0x5000);
    assert_eq!(Odd::DIRECT_MEMORY_ACCESS_REGION_PAGES, 5);
    type Uneven = layout::DirectMemoryAccessRegionLayout<2, 3>;
    assert_eq!(Uneven::DIRECT_MEMORY_ACCESS_REGION_BYTES, 0x4800);
    assert_eq!(Uneven::DIRECT_MEMORY_ACCESS_REGION_PAGES, 5, "rounded up");
    assert_eq!(layout::MAXIMUM_RING_ENTRIES, 256);
}
