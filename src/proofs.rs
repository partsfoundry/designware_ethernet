//! **The Kani proofs**: claims that hold for every value a device or a register can present.

use super::*;

/// Falsification: replayable `falsifications/proofs.a_delivered_frame_always_fits_the_buffer_and_the_room.patch`
/// **No word a device can write makes the driver read outside a buffer or past its caller's
/// space.** Word 3 of a receive descriptor is entirely the device's; this is every value of it.
///
#[kani::proof]
fn a_delivered_frame_always_fits_the_buffer_and_the_room() {
    let descriptor_word_3: u32 = kani::any();
    let room: usize = kani::any();
    if let ReceiveVerdict::Frame(n) = receive_verdict(descriptor_word_3, room) {
        assert!(n <= room);
        assert!(n <= MAXIMUM_FRAME_BYTES);
        assert!(n as u64 + CRC_BYTES as u64 <= BUFFER_BYTES);
    }
}

/// Falsification: replayable `falsifications/proofs.every_ring_offset_is_inside_the_region.patch`
/// **Every descriptor and buffer offset, for any index, lies inside the region.**
///
#[kani::proof]
fn every_ring_offset_is_inside_the_region() {
    let i: u16 = kani::any();
    assert!(layout::receive_descriptor(i) + DESCRIPTOR_BYTES <= layout::TRANSMIT_RING);
    assert!(layout::transmit_descriptor(i) + DESCRIPTOR_BYTES <= layout::RECEIVE_BUFFERS);
    assert!(layout::receive_buffer(i) + BUFFER_BYTES <= layout::TRANSMIT_BUFFERS);
    assert!(layout::transmit_buffer(i) + BUFFER_BYTES <= layout::DIRECT_MEMORY_ACCESS_REGION_BYTES);
}

/// Every offset of the layout of `RECEIVE_RING_ENTRIES` and `TRANSMIT_RING_ENTRIES` descriptors,
/// for index `i`, lies inside its part of that layout's region.
fn layout_offsets_are_inside_the_region<
    const RECEIVE_RING_ENTRIES: u16,
    const TRANSMIT_RING_ENTRIES: u16,
>(
    i: u16,
) {
    type Layout<const R: u16, const T: u16> = layout::DirectMemoryAccessRegionLayout<R, T>;
    let region_bytes =
        Layout::<RECEIVE_RING_ENTRIES, TRANSMIT_RING_ENTRIES>::DIRECT_MEMORY_ACCESS_REGION_BYTES;
    let transmit_buffers = Layout::<RECEIVE_RING_ENTRIES, TRANSMIT_RING_ENTRIES>::TRANSMIT_BUFFERS;
    assert!(
        Layout::<RECEIVE_RING_ENTRIES, TRANSMIT_RING_ENTRIES>::receive_descriptor(i)
            + DESCRIPTOR_BYTES
            <= layout::TRANSMIT_RING
    );
    assert!(
        Layout::<RECEIVE_RING_ENTRIES, TRANSMIT_RING_ENTRIES>::transmit_descriptor(i)
            + DESCRIPTOR_BYTES
            <= layout::RECEIVE_BUFFERS
    );
    assert!(
        Layout::<RECEIVE_RING_ENTRIES, TRANSMIT_RING_ENTRIES>::receive_buffer(i) + BUFFER_BYTES
            <= transmit_buffers
    );
    assert!(
        Layout::<RECEIVE_RING_ENTRIES, TRANSMIT_RING_ENTRIES>::transmit_buffer(i) + BUFFER_BYTES
            <= region_bytes
    );
    assert!(region_bytes <= 1 << 32);
}

/// Falsification: replayable `falsifications/proofs.every_ring_offset_is_inside_the_region_at_the_extreme_sizes.patch`
/// **Every descriptor and buffer offset, for any index, lies inside the region at the sizes a
/// caller may choose**: the smallest and largest rings, each beside the other and beside itself.
///
#[kani::proof]
fn every_ring_offset_is_inside_the_region_at_the_extreme_sizes() {
    let i: u16 = kani::any();
    layout_offsets_are_inside_the_region::<2, 2>(i);
    layout_offsets_are_inside_the_region::<2, { layout::MAXIMUM_RING_ENTRIES }>(i);
    layout_offsets_are_inside_the_region::<{ layout::MAXIMUM_RING_ENTRIES }, 2>(i);
    layout_offsets_are_inside_the_region::<
        { layout::MAXIMUM_RING_ENTRIES },
        { layout::MAXIMUM_RING_ENTRIES },
    >(i);
}

/// Falsification: replayable `falsifications/proofs.a_link_is_decoded_only_from_what_the_registers_say.patch`
/// **Whatever the physical layer device answers, the link decode returns a link only the registers justify.** All
/// six registers are the device's, so each is every value. A link needs the status bit up and the
/// physical layer device not isolated; with autonegotiation on it also needs autonegotiation complete, and the
/// speed and duplex are abilities both ends advertise; with it off they are the forced bits. The
/// decode also ends, with no panic, on every combination, which Kani checks of every function it
/// runs.
///
#[kani::proof]
fn a_link_is_decoded_only_from_what_the_registers_say() {
    let basic_mode_status: u16 = kani::any();
    let basic_mode_control: u16 = kani::any();
    let autonegotiation_advertisement: u16 = kani::any();
    let link_partner_abilities: u16 = kani::any();
    let control_1000base_t: u16 = kani::any();
    let status_1000base_t: u16 = kani::any();
    if let Some(link) = motorcomm_physical_layer_device::link_from_registers(
        basic_mode_status,
        basic_mode_control,
        autonegotiation_advertisement,
        link_partner_abilities,
        control_1000base_t,
        status_1000base_t,
    ) {
        assert!(basic_mode_status & management_data_io::BASIC_MODE_STATUS_LINK_STATUS != 0);
        assert!(basic_mode_control & management_data_io::BASIC_MODE_CONTROL_ISOLATE == 0);
        if basic_mode_control & management_data_io::BASIC_MODE_CONTROL_AUTONEGOTIATION_ENABLE == 0 {
            assert!(
                link.full_duplex
                    == (basic_mode_control & management_data_io::BASIC_MODE_CONTROL_FULL_DUPLEX
                        != 0)
            );
        } else {
            assert!(
                basic_mode_status & management_data_io::BASIC_MODE_STATUS_AUTONEGOTIATION_COMPLETE
                    != 0
            );
            let common = autonegotiation_advertisement & link_partner_abilities;
            let gigabit_full = control_1000base_t
                & management_data_io::CONTROL_1000BASE_T_ADVERTISE_FULL_DUPLEX
                != 0
                && status_1000base_t
                    & management_data_io::STATUS_1000BASE_T_LINK_PARTNER_FULL_DUPLEX_CAPABLE
                    != 0;
            let gigabit_half = control_1000base_t
                & management_data_io::CONTROL_1000BASE_T_ADVERTISE_HALF_DUPLEX
                != 0
                && status_1000base_t
                    & management_data_io::STATUS_1000BASE_T_LINK_PARTNER_HALF_DUPLEX_CAPABLE
                    != 0;
            match link.speed {
                link::LinkSpeed::OneGigabitPerSecond => {
                    assert!(gigabit_full || gigabit_half);
                    assert!(link.full_duplex == gigabit_full);
                }
                link::LinkSpeed::HundredMegabitsPerSecond => {
                    assert!(!gigabit_full && !gigabit_half);
                    assert!(common & (management_data_io::AUTONEGOTIATION_LINK_PARTNER_100BASE_TWISTED_PAIR_FULL_DUPLEX | management_data_io::AUTONEGOTIATION_LINK_PARTNER_100BASE_TWISTED_PAIR | management_data_io::AUTONEGOTIATION_LINK_PARTNER_100BASE_T4) != 0);
                }
                link::LinkSpeed::TenMegabitsPerSecond => {
                    assert!(!gigabit_full && !gigabit_half);
                    assert!(common & (management_data_io::AUTONEGOTIATION_LINK_PARTNER_100BASE_TWISTED_PAIR_FULL_DUPLEX | management_data_io::AUTONEGOTIATION_LINK_PARTNER_100BASE_TWISTED_PAIR | management_data_io::AUTONEGOTIATION_LINK_PARTNER_100BASE_T4) == 0);
                    assert!(
                        common
                            & (management_data_io::AUTONEGOTIATION_LINK_PARTNER_10BASE_T_FULL_DUPLEX
                                | management_data_io::AUTONEGOTIATION_LINK_PARTNER_10BASE_T)
                            != 0
                    );
                }
            }
        }
    }
}

/// Falsification: replayable `falsifications/proofs.a_transmit_descriptor_keeps_its_length_inside_its_fields.patch`
/// **A transmit descriptor carries the buffer address untouched and a length that fits both of its
/// fields, for every address and every length.** The device owns it, it is the first and last
/// segment, word 3's length is the frame length masked to its 15 bits, and word 2's buffer length
/// is the same length masked to its 14 bits. The length never reaches the flag bits above it.
///
#[kani::proof]
fn a_transmit_descriptor_keeps_its_length_inside_its_fields() {
    let address: u64 = kani::any();
    let length: u16 = kani::any();
    let [low, high] = transmit_descriptor_words(address, length);
    let word_2 = high as u32;
    let word_3 = (high >> 32) as u32;
    assert!(low == address);
    let frame_length = length as u32 & TRANSMIT_DESCRIPTOR_WORD_3_FRAME_LENGTH_BYTES_MASK;
    assert!(word_3 & TRANSMIT_DESCRIPTOR_WORD_3_FRAME_LENGTH_BYTES_MASK == frame_length);
    assert!(word_3 & TRANSMIT_DESCRIPTOR_WORD_3_OWNED_BY_DEVICE != 0);
    assert!(word_3 & TRANSMIT_DESCRIPTOR_WORD_3_FIRST_SEGMENT != 0);
    assert!(word_3 & TRANSMIT_DESCRIPTOR_WORD_3_LAST_SEGMENT != 0);
    assert!(
        word_3
            & !(TRANSMIT_DESCRIPTOR_WORD_3_FRAME_LENGTH_BYTES_MASK
                | TRANSMIT_DESCRIPTOR_WORD_3_OWNED_BY_DEVICE
                | TRANSMIT_DESCRIPTOR_WORD_3_FIRST_SEGMENT
                | TRANSMIT_DESCRIPTOR_WORD_3_LAST_SEGMENT)
            == 0
    );
    assert!(
        word_2 & TRANSMIT_DESCRIPTOR_WORD_2_BUFFER_1_LENGTH_BYTES_MASK
            == frame_length & TRANSMIT_DESCRIPTOR_WORD_2_BUFFER_1_LENGTH_BYTES_MASK
    );
    assert!(word_2 & TRANSMIT_DESCRIPTOR_WORD_2_INTERRUPT_ON_COMPLETION != 0);
}

/// Falsification: replayable `falsifications/proofs.a_management_data_io_command_word_keeps_each_bus_address_in_its_own_field.patch`
/// **An MDIO command word holds its two addresses in their own five-bit fields, whatever address
/// the caller passes.** An address above 31 is reduced and never spills into the neighboring
/// field, the clock range field holds the range asked for, whichever it is, the operation bits say
/// read or write as asked, and the busy bit that starts the command is set.
///
#[kani::proof]
fn a_management_data_io_command_word_keeps_each_bus_address_in_its_own_field() {
    let device: u8 = kani::any();
    let register: u8 = kani::any();
    let write: bool = kani::any();
    let range_index: usize = kani::any();
    kani::assume(range_index < management_data_io::ClockRange::ALL.len());
    let clock_range = management_data_io::ClockRange::ALL[range_index];
    let word = management_data_io::command_word(clock_range, device, register, write);
    assert!(
        (word >> management_data_io::PHYSICAL_LAYER_DEVICE_BUS_ADDRESS_SHIFT) & 0x1f
            == (device & 0x1f) as u32
    );
    assert!(
        (word >> management_data_io::REGISTER_BUS_ADDRESS_SHIFT) & 0x1f == (register & 0x1f) as u32
    );
    assert!(
        (word >> management_data_io::CLOCK_RANGE_SHIFT)
            & management_data_io::CLOCK_RANGE_FIELD_MASK
            == clock_range.field()
    );
    assert!(word & management_data_io::COMMAND_BUSY != 0);
    let operation = word & (0x3 << 2);
    if write {
        assert!(operation == management_data_io::OPERATION_COMMAND_WRITE);
    } else {
        assert!(operation == management_data_io::OPERATION_COMMAND_READ);
    }
    assert!(word >> 26 == 0);
}

/// Falsification: replayable `falsifications/proofs.a_coherent_verdict_needs_every_account_to_agree.patch`
/// **The coherence verdict says "coherent" only when every account agrees, and a bus error is never
/// called anything else.** From any observation: a fatal bus error in the status word gives the bus
/// error verdict; `Coherent` needs the receive descriptor handed back, the payload to match the
/// probe frame byte for byte, and the delivered length to be the probe's.
///
#[kani::proof]
fn a_coherent_verdict_needs_every_account_to_agree() {
    use cache_coherence::{Observation, Payload, Verdict, classify};
    let payload = match kani::any::<u8>() % 3 {
        0 => Payload::Matches,
        1 => Payload::Poison,
        _ => Payload::Other,
    };
    let observation = Observation {
        receive_descriptor_word_3: kani::any(),
        transmit_descriptor_word_3: kani::any(),
        status: kani::any(),
        payload,
    };
    let verdict = classify(&observation);
    if observation.status & registers::CHANNEL_STATUS_FATAL_BUS_ERROR != 0 {
        assert!(verdict == Verdict::BusError);
    }
    if verdict == Verdict::Coherent {
        assert!(observation.status & registers::CHANNEL_STATUS_FATAL_BUS_ERROR == 0);
        assert!(
            observation.receive_descriptor_word_3 & RECEIVE_DESCRIPTOR_WORD_3_OWNED_BY_DEVICE == 0
        );
        assert!(observation.payload == Payload::Matches);
        assert!(
            receive_verdict(
                observation.receive_descriptor_word_3,
                cache_coherence::PROBE_FRAME_BYTES
            ) == ReceiveVerdict::Frame(cache_coherence::PROBE_FRAME_BYTES)
        );
    }
}
