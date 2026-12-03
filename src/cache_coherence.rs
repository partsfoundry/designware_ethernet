//! **Is device DMA coherent with the CPU's caches on this machine? Measured, not assumed.**
//!
//! Once per bring-up, before any frame is trusted, with the controller in MAC loopback and only
//! ordinary cached stores and the data plane's barrier: post the receive ring, fill receive buffer
//! 0 with [`POISON`] and **read it back** (so a write-back cache the device does not snoop holds
//! the poison when the device writes), queue [`probe_frame`], poll receive descriptor 0 for up to
//! [`WAIT_MICROSECONDS`], then read the channel status register. [`classify`] compares the two accounts; the
//! status register is read over memory-mapped input and output (MMIO), which no cache stands in front of, so a non-coherent machine
//! fails in a way that names the direction.
//!
//! The probe needs the physical layer device's receive clock, cable or no cable: MAC loopback turns
//! the transmit path back inside the MAC, but the MAC is clocked from the physical layer device.
//! That is why the bring-up keeps the clock running with no cable, and without it the software
//! reset before the probe does not complete, so the bring-up refuses before the probe runs.

use crate::data_plane::Rings;
use crate::{
    CRC_BYTES, DirectMemoryAccessRegion, RECEIVE_DESCRIPTOR_WORD_3_OWNED_BY_DEVICE, ReceiveVerdict,
    StationMacAddress, Tails, TransmitError, layout, receive_verdict, registers,
};

/// The probe frame's `EtherType`: IEEE 802's first local experimental type, which no real
/// protocol uses and no switch acts on (it never leaves the MAC anyway).
pub(crate) const PROBE_ETHERTYPE: u16 = 0x88b5;
/// The probe frame's length, CRC excluded: comfortably more than one cache line, so a stale line
/// anywhere in it is seen.
pub(crate) const PROBE_FRAME_BYTES: usize = 128;
/// What receive buffer 0 holds before the device writes it. Never a byte of [`probe_frame`]'s
/// payload, so a buffer still holding it cannot be mistaken for a delivery.
pub const POISON: u8 = 0xa5;
/// How long the caller waits for receive descriptor 0 before reading the device's account. A
/// 128-byte frame at any speed through a loopback is microseconds; a hundred milliseconds is
/// slack for a slow first descriptor fetch, not a guess at the wire.
pub const WAIT_MICROSECONDS: u64 = 100_000;

/// **The probe frame**: addressed from and to `station_mac_address` (so the packet filter passes it),
/// the experimental `EtherType`, and a payload whose every byte differs from [`POISON`] and from
/// zero.
pub fn probe_frame(station_mac_address: StationMacAddress) -> [u8; PROBE_FRAME_BYTES] {
    let station_mac_address = station_mac_address.octets();
    let mut frame = [0u8; PROBE_FRAME_BYTES];
    frame[..6].copy_from_slice(&station_mac_address);
    frame[6..12].copy_from_slice(&station_mac_address);
    frame[12..14].copy_from_slice(&PROBE_ETHERTYPE.to_be_bytes());
    for (index, byte) in frame[14..].iter_mut().enumerate() {
        // 0x40 to 0x7f, repeating: never 0xa5 and never zero.
        *byte = 0x40 | (index as u8 & 0x3f);
    }
    frame
}

/// The probe payload byte's set bit and its six-bit counter share no bit, so the byte is 0x40 to
/// 0x7f under `|` and under `^` alike, which the compiler checks here; the mutation exemption for
/// `probe_frame` names this constant. A compile-time gate, not a runtime check: it must fail the
/// build if the two ever share a bit. The clippy lints read any constant assertion as a runtime
/// suspicion and fold it; that is what a gate is, allowed here for exactly that reason.
#[allow(clippy::assertions_on_constants, clippy::eq_op)]
#[allow(dead_code)]
pub(crate) const PROBE_PAYLOAD_SET_BIT_AND_COUNTER_DO_NOT_OVERLAP: () = assert!(0x40 & 0x3f == 0);

/// **Steps 1 to 3**: post the receive ring, poison and read back receive buffer 0, queue the
/// probe frame. The controller must already be configured and started in loopback; the receive
/// tail write in step 1 and the transmit tail write in step 3 are what set it moving. Crate-private:
/// it hands the device a region it only borrows, and the bring-up, which stops the device before
/// it returns, is its one caller.
///
/// # Errors
///
/// The [`TransmitError`] the transmit gives for the probe frame, which on a ring just posted means
/// the transmit ring was not empty.
pub(crate) fn prepare<const RECEIVE_RING_ENTRIES: u16, const TRANSMIT_RING_ENTRIES: u16>(
    data_plane: &mut Rings<RECEIVE_RING_ENTRIES, TRANSMIT_RING_ENTRIES>,
    region: &mut impl DirectMemoryAccessRegion,
    tails: &mut impl Tails,
    station_mac_address: StationMacAddress,
) -> Result<(), TransmitError> {
    data_plane.post(region, tails);
    let poison = [POISON; PROBE_FRAME_BYTES + CRC_BYTES];
    region.write_bytes(
        layout::DirectMemoryAccessRegionLayout::<RECEIVE_RING_ENTRIES, TRANSMIT_RING_ENTRIES>::receive_buffer(0),
        &poison,
    );
    // A copy of the poison, so the read-back covers exactly the bytes poisoned: a second length
    // written out here could drift from the first, and `simulator::Memory`'s write-allocate cache would
    // hide a short one.
    let mut back = poison;
    region.read_bytes(
        layout::DirectMemoryAccessRegionLayout::<RECEIVE_RING_ENTRIES, TRANSMIT_RING_ENTRIES>::receive_buffer(0),
        &mut back,
    );
    data_plane.transmit(region, tails, &probe_frame(station_mac_address))
}

/// **Step 4's poll**: has the CPU seen receive descriptor 0 handed back?
pub fn is_delivered(region: &impl DirectMemoryAccessRegion) -> bool {
    (region.read_u64(layout::receive_descriptor(0) + 8) >> 32) as u32
        & RECEIVE_DESCRIPTOR_WORD_3_OWNED_BY_DEVICE
        == 0
}

/// What receive buffer 0 held when it was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Payload {
    /// The probe frame, byte for byte.
    Matches,
    /// The poison, untouched: the device's write is not what the CPU read.
    Poison,
    /// Something else: the device sent bytes the CPU did not write.
    Other,
}

/// Everything the probe saw: the CPU's view of the ring and buffer, and the device's view of
/// itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Observation {
    /// Receive descriptor 0's word 3, read by the CPU.
    pub receive_descriptor_word_3: u32,
    /// Transmit descriptor 0's word 3, read by the CPU.
    pub transmit_descriptor_word_3: u32,
    /// `registers::CHANNEL_STATUS_REGISTER`, read through MMIO.
    pub status: u32,
    /// Receive buffer 0, judged.
    pub payload: Payload,
}

impl Observation {
    /// **An observation from its four parts**, for a caller that carries one across a boundary
    /// the struct cannot cross, such as a report packed into words, and rebuilds it on the far
    /// side. The struct stays `#[non_exhaustive]`, so a later field arrives with a default here
    /// rather than breaking every caller that names the fields.
    #[must_use]
    pub const fn new(
        receive_descriptor_word_3: u32,
        transmit_descriptor_word_3: u32,
        status: u32,
        payload: Payload,
    ) -> Self {
        Observation {
            receive_descriptor_word_3,
            transmit_descriptor_word_3,
            status,
            payload,
        }
    }
}

/// **Read the CPU's half of the observation** and pair it with the device's status word.
pub fn observe(
    region: &impl DirectMemoryAccessRegion,
    station_mac_address: StationMacAddress,
    status: u32,
) -> Observation {
    let receive_descriptor_word_3 =
        (region.read_u64(layout::receive_descriptor(0) + 8) >> 32) as u32;
    let transmit_descriptor_word_3 =
        (region.read_u64(layout::transmit_descriptor(0) + 8) >> 32) as u32;
    let mut got = [0u8; PROBE_FRAME_BYTES];
    region.read_bytes(layout::receive_buffer(0), &mut got);
    let payload = if got == probe_frame(station_mac_address) {
        Payload::Matches
    } else if got.iter().all(|&b| b == POISON) {
        Payload::Poison
    } else {
        Payload::Other
    };
    Observation {
        receive_descriptor_word_3,
        transmit_descriptor_word_3,
        status,
        payload,
    }
}

/// The probe's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Verdict {
    /// **Coherent in both directions.** The device read descriptors and a payload the CPU had
    /// only written into its cache, and the CPU read a descriptor and a payload over lines it had
    /// cached before the device wrote them, all byte for byte.
    Coherent,
    /// The device reported descriptors unavailable without completing them: it fetched what was
    /// in memory, not what the CPU had written. **CPU-to-device is not coherent**: a clean is
    /// needed before every tail write.
    DeviceCannotSeeCpuWrites,
    /// The device reports a frame received and the CPU still sees the descriptor as the
    /// device's. **Device-to-CPU is not coherent**: an invalidate is needed before every read.
    CpuCannotSeeDeviceWrites,
    /// The CPU sees the write-back, and the buffer still holds the poison: descriptors and data
    /// disagree, so device-to-CPU is not coherent for at least the buffer's lines.
    ReceivedPayloadStale,
    /// A frame arrived whole and it is not the frame the CPU wrote: the device transmitted what
    /// was in memory rather than what was in the cache. A delivered descriptor that is not the
    /// probe's whole frame (an error summary, another length) over a payload that matches gives this
    /// verdict too, since the device's account of the frame is still not the one the CPU wrote.
    TransmittedPayloadStale,
    /// The DMA reported a fatal bus error: an address the interconnect refused. Not a coherence
    /// answer at all; the region or the bus setup is wrong.
    BusError,
    /// Nothing completed and nothing was refused: the loopback never ran. No answer, and the
    /// driver says so rather than assuming either.
    Inconclusive,
}

/// What `verdict` says, in lower case with no closing period, for an error's message.
pub(crate) const fn verdict_text(verdict: Verdict) -> &'static str {
    match verdict {
        Verdict::Coherent => "coherent in both directions",
        Verdict::DeviceCannotSeeCpuWrites => "the device cannot see the CPU's writes",
        Verdict::CpuCannotSeeDeviceWrites => "the CPU cannot see the device's writes",
        Verdict::ReceivedPayloadStale => "the received payload was stale",
        Verdict::TransmittedPayloadStale => "the transmitted payload was stale",
        Verdict::BusError => "the DMA reported a fatal bus error",
        Verdict::Inconclusive => "the loopback never ran, so the probe measured nothing",
    }
}

/// **Compare the two accounts.**
pub fn classify(observation: &Observation) -> Verdict {
    let status = observation.status;
    if status & registers::CHANNEL_STATUS_FATAL_BUS_ERROR != 0 {
        return Verdict::BusError;
    }
    if observation.receive_descriptor_word_3 & RECEIVE_DESCRIPTOR_WORD_3_OWNED_BY_DEVICE == 0 {
        return match (
            observation.payload,
            receive_verdict(observation.receive_descriptor_word_3, PROBE_FRAME_BYTES),
        ) {
            (Payload::Matches, ReceiveVerdict::Frame(PROBE_FRAME_BYTES)) => Verdict::Coherent,
            (Payload::Poison, _) => Verdict::ReceivedPayloadStale,
            // A matching payload under a descriptor that is not `Frame(PROBE_FRAME_BYTES)` lands
            // here too: the descriptor disagrees rather than the payload.
            _ => Verdict::TransmittedPayloadStale,
        };
    }
    if status & registers::CHANNEL_STATUS_RECEIVE_INTERRUPT != 0 {
        return Verdict::CpuCannotSeeDeviceWrites;
    }
    let transmit_refused = status & registers::CHANNEL_STATUS_TRANSMIT_BUFFER_UNAVAILABLE != 0
        && status & registers::CHANNEL_STATUS_TRANSMIT_INTERRUPT == 0;
    let receive_refused = status & registers::CHANNEL_STATUS_RECEIVE_BUFFER_UNAVAILABLE != 0;
    if transmit_refused || receive_refused {
        return Verdict::DeviceCannotSeeCpuWrites;
    }
    Verdict::Inconclusive
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::{Link, LinkSpeed};
    use crate::network_interface_controller::{self as controller, Identity};
    use crate::simulator::{BUS_CONFIGURATION, Memory, NetworkInterfaceController};
    use crate::{
        Hardware, RECEIVE_DESCRIPTOR_WORD_3_FIRST_DESCRIPTOR,
        RECEIVE_DESCRIPTOR_WORD_3_LAST_DESCRIPTOR, RECEIVE_ENTRIES,
        TRANSMIT_DESCRIPTOR_WORD_3_OWNED_BY_DEVICE, TRANSMIT_ENTRIES,
    };

    /// Whether the transmit descriptor was handed back to the CPU.
    const fn is_transmit_complete(observation: &Observation) -> bool {
        observation.transmit_descriptor_word_3 & TRANSMIT_DESCRIPTOR_WORD_3_OWNED_BY_DEVICE == 0
    }

    /// How many receive descriptors the probe posts: every one but the held-back slot.
    const POSTED_RECEIVE_ENTRIES: u16 = RECEIVE_ENTRIES - 1;

    const PHYSICAL_ADDRESS: u64 = 0x4800_0000;
    const STATION_MAC_ADDRESS: StationMacAddress =
        match StationMacAddress::new([0x6c, 0xcf, 0x39, 0x00, 0x47, 0x2c]) {
            Ok(station) => station,
            Err(_) => panic!("a station address"),
        };
    const GIGABIT: Link = Link {
        speed: LinkSpeed::OneGigabitPerSecond,
        full_duplex: true,
    };

    /// The whole probe, as the kernel half runs it, against a controller whose memory behaves as
    /// `memory` says and whose loopback works when `loops` is true.
    fn run(memory: Memory, loops: bool) -> Verdict {
        let mut network_interface_controller =
            NetworkInterfaceController::new(PHYSICAL_ADDRESS, memory);
        if !loops {
            network_interface_controller.break_loopback();
        }
        let id = Identity::read(&mut network_interface_controller);
        controller::configure_at::<RECEIVE_ENTRIES, TRANSMIT_ENTRIES>(
            &mut network_interface_controller,
            &id,
            &BUS_CONFIGURATION,
            PHYSICAL_ADDRESS,
            STATION_MAC_ADDRESS,
        )
        .unwrap();
        controller::start(&mut network_interface_controller, GIGABIT, true);
        let mut data_plane = Rings::<RECEIVE_ENTRIES, TRANSMIT_ENTRIES>::new();
        network_interface_controller
            .with(|r, t| prepare(&mut data_plane, r, t, STATION_MAC_ADDRESS))
            .unwrap();
        let mut waited = 0;
        while !network_interface_controller.with(|r, _| is_delivered(r))
            && waited < WAIT_MICROSECONDS
        {
            network_interface_controller.delay_microseconds(1000);
            waited += 1000;
        }
        let status = network_interface_controller.read(registers::CHANNEL_STATUS_REGISTER);
        let o = network_interface_controller.with(|r, _| observe(r, STATION_MAC_ADDRESS, status));
        classify(&o)
    }

    #[test]
    fn a_coherent_machine_reads_coherent() {
        assert_eq!(
            run(Memory::coherent(PHYSICAL_ADDRESS), true),
            Verdict::Coherent
        );
    }

    #[test]
    fn a_write_back_cache_the_device_does_not_snoop_is_caught_on_the_way_out() {
        assert_eq!(
            run(Memory::write_back_unsnooped(PHYSICAL_ADDRESS), true),
            Verdict::DeviceCannotSeeCpuWrites
        );
    }

    #[test]
    fn a_cache_the_device_writes_around_is_caught_on_the_way_in() {
        assert_eq!(
            run(Memory::write_through_unsnooped(PHYSICAL_ADDRESS), true),
            Verdict::CpuCannotSeeDeviceWrites
        );
    }

    #[test]
    fn a_loopback_that_never_runs_is_inconclusive_not_coherent() {
        assert_eq!(
            run(Memory::coherent(PHYSICAL_ADDRESS), false),
            Verdict::Inconclusive
        );
    }

    #[test]
    fn the_probe_frame_is_never_mistaken_for_poison_or_silence() {
        let f = probe_frame(STATION_MAC_ADDRESS);
        assert!(f[14..].iter().all(|&b| b != POISON && b != 0));
        assert_eq!(&f[..6], &STATION_MAC_ADDRESS.octets());
        assert_eq!(u16::from_be_bytes([f[12], f[13]]), PROBE_ETHERTYPE);
    }

    #[test]
    fn a_whole_frame_that_is_not_the_one_written_is_a_stale_transmit() {
        let o = Observation {
            receive_descriptor_word_3: RECEIVE_DESCRIPTOR_WORD_3_FIRST_DESCRIPTOR
                | RECEIVE_DESCRIPTOR_WORD_3_LAST_DESCRIPTOR
                | (PROBE_FRAME_BYTES + CRC_BYTES) as u32,
            transmit_descriptor_word_3: 0,
            status: registers::CHANNEL_STATUS_RECEIVE_INTERRUPT
                | registers::CHANNEL_STATUS_TRANSMIT_INTERRUPT,
            payload: Payload::Other,
        };
        assert_eq!(classify(&o), Verdict::TransmittedPayloadStale);
        let o = Observation {
            payload: Payload::Poison,
            ..o
        };
        assert_eq!(classify(&o), Verdict::ReceivedPayloadStale);
        let o = Observation {
            status: o.status | registers::CHANNEL_STATUS_FATAL_BUS_ERROR,
            ..o
        };
        assert_eq!(classify(&o), Verdict::BusError);
    }

    #[test]
    fn an_ordinary_transmit_suspend_after_a_completion_is_not_a_refusal() {
        // A transmit DMA that sent its one frame then found the next slot empty sets TI and TBU
        // together; that is success, and only the receive side's silence makes it inconclusive.
        let o = Observation {
            receive_descriptor_word_3: RECEIVE_DESCRIPTOR_WORD_3_OWNED_BY_DEVICE,
            transmit_descriptor_word_3: 0,
            status: registers::CHANNEL_STATUS_TRANSMIT_INTERRUPT
                | registers::CHANNEL_STATUS_TRANSMIT_BUFFER_UNAVAILABLE,
            payload: Payload::Poison,
        };
        assert_eq!(classify(&o), Verdict::Inconclusive);
        assert!(is_transmit_complete(&o));
    }

    /// The payload bytes run `0x40` to `0x7f` and repeat: the bytes `the_probe_frame_is_never_
    /// mistaken_for_poison_or_silence` relies on, pinned at both ends of a lap.
    #[test]
    fn the_payload_counts_from_0x40_and_wraps_at_0x7f() {
        let f = probe_frame(STATION_MAC_ADDRESS);
        assert_eq!(
            [f[14], f[15], f[14 + 63], f[14 + 64]],
            [0x40, 0x41, 0x7f, 0x40]
        );
    }

    /// **Step 2 poisons the frame and its CRC, and nothing past them**, so whatever the device
    /// writes into those bytes replaces poison, and the read-back covers every line it touches.
    /// Step 3 has queued the frame and the device has not run yet: descriptor 0 is still its.
    #[test]
    fn prepare_poisons_exactly_the_frame_and_its_crc_and_waits_on_descriptor_0() {
        let mut network_interface_controller =
            NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
        let id = Identity::read(&mut network_interface_controller);
        controller::configure_at::<RECEIVE_ENTRIES, TRANSMIT_ENTRIES>(
            &mut network_interface_controller,
            &id,
            &BUS_CONFIGURATION,
            PHYSICAL_ADDRESS,
            STATION_MAC_ADDRESS,
        )
        .unwrap();
        controller::start(&mut network_interface_controller, GIGABIT, true);
        let mut data_plane = Rings::<RECEIVE_ENTRIES, TRANSMIT_ENTRIES>::new();
        network_interface_controller
            .with(|r, t| prepare(&mut data_plane, r, t, STATION_MAC_ADDRESS))
            .unwrap();
        network_interface_controller.with(|r, _| {
            let mut b = [0u8; PROBE_FRAME_BYTES + CRC_BYTES + 1];
            r.read_bytes(layout::receive_buffer(0), &mut b);
            assert!(
                b[..PROBE_FRAME_BYTES + CRC_BYTES]
                    .iter()
                    .all(|&x| x == POISON)
            );
            assert_eq!(b[PROBE_FRAME_BYTES + CRC_BYTES], 0);
            assert!(!is_delivered(r));
        });
        assert_eq!(
            network_interface_controller.receive_available(),
            usize::from(POSTED_RECEIVE_ENTRIES)
        );
        assert_eq!(POSTED_RECEIVE_ENTRIES, 63);
    }

    /// After a coherent loopback, the CPU sees receive descriptor 0 handed back and transmit
    /// descriptor 0's write-back: first and last, its length, no ownership.
    #[test]
    fn a_completed_loopback_is_seen_on_both_rings() {
        let mut network_interface_controller =
            NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
        let id = Identity::read(&mut network_interface_controller);
        controller::configure_at::<RECEIVE_ENTRIES, TRANSMIT_ENTRIES>(
            &mut network_interface_controller,
            &id,
            &BUS_CONFIGURATION,
            PHYSICAL_ADDRESS,
            STATION_MAC_ADDRESS,
        )
        .unwrap();
        controller::start(&mut network_interface_controller, GIGABIT, true);
        let mut data_plane = Rings::<RECEIVE_ENTRIES, TRANSMIT_ENTRIES>::new();
        network_interface_controller
            .with(|r, t| prepare(&mut data_plane, r, t, STATION_MAC_ADDRESS))
            .unwrap();
        network_interface_controller.step();
        let o = network_interface_controller.with(|r, _| {
            assert!(is_delivered(r));
            observe(r, STATION_MAC_ADDRESS, 0)
        });
        assert_eq!(
            o.transmit_descriptor_word_3,
            crate::TRANSMIT_DESCRIPTOR_WORD_3_FIRST_SEGMENT
                | crate::TRANSMIT_DESCRIPTOR_WORD_3_LAST_SEGMENT
                | PROBE_FRAME_BYTES as u32
        );
        assert!(is_transmit_complete(&o));
        assert_eq!(o.payload, Payload::Matches);
        assert!(!is_transmit_complete(&Observation {
            transmit_descriptor_word_3: crate::TRANSMIT_DESCRIPTOR_WORD_3_OWNED_BY_DEVICE,
            ..o
        }));
    }

    /// A buffer of nothing but poison reads as poison, and one of zeros as neither poison nor
    /// the frame.
    #[test]
    fn a_buffer_is_judged_poison_only_when_every_byte_is() {
        let mut network_interface_controller =
            NetworkInterfaceController::new(PHYSICAL_ADDRESS, Memory::coherent(PHYSICAL_ADDRESS));
        let judged = |network_interface_controller: &mut NetworkInterfaceController, fill: u8| {
            network_interface_controller.with(|r, _| {
                r.write_bytes(layout::receive_buffer(0), &[fill; PROBE_FRAME_BYTES]);
                observe(r, STATION_MAC_ADDRESS, 0).payload
            })
        };
        assert_eq!(
            judged(&mut network_interface_controller, POISON),
            Payload::Poison
        );
        assert_eq!(judged(&mut network_interface_controller, 0), Payload::Other);
    }

    /// Silence from the device, with no completion, is no answer: a transmit side that neither
    /// completed nor reported a descriptor unavailable has refused nothing.
    #[test]
    fn a_status_of_nothing_is_inconclusive() {
        let o = Observation {
            receive_descriptor_word_3: RECEIVE_DESCRIPTOR_WORD_3_OWNED_BY_DEVICE,
            transmit_descriptor_word_3: TRANSMIT_DESCRIPTOR_WORD_3_OWNED_BY_DEVICE,
            status: 0,
            payload: Payload::Poison,
        };
        assert_eq!(classify(&o), Verdict::Inconclusive);
    }

    /// Each part lands in its own field, none swapped with another of the same type.
    #[test]
    fn new_keeps_each_part_where_it_was_given() {
        let o = Observation::new(1, 2, 3, Payload::Poison);
        assert_eq!(
            (
                o.receive_descriptor_word_3,
                o.transmit_descriptor_word_3,
                o.status,
                o.payload
            ),
            (1, 2, 3, Payload::Poison)
        );
    }
}
