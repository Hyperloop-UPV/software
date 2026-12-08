//! Boards and their packet definitions.
//!
//! [`PodData`] is the whole vehicle as described by the ADJ: every board,
//! and every packet each board can send or receive.
//!
//! This module only carries fields we have solid grounds for: `id`,
//! `name`, whether a packet is data or an order, and its
//! measurements. Framing details that might still apply per packet (cycle
//! time, raw byte count...) are not confirmed for ADJv3 yet, so they are
//! left out rather than guessed — add them once the packet-level JSON
//! shape is settled.

use super::{AdjId, BoardId, MacAddress, Measurement, MessageLevel};
use std::collections::HashMap;
use std::net::IpAddr;

/// What type of packet a [`PacketDef`] declares, carrying whatever
/// measurement shape — if any — is specific to that type. Not every type
/// has measurements, so this says so in the type instead of forcing every
/// [`PacketDef`] through one shared `measurements: Vec<Measurement>` field
/// regardless of whether that's meaningful for it.
#[derive(Debug, Clone, PartialEq)]
pub enum PacketType {
    /// A board's periodic telemetry: one value per measurement, decoded
    /// positionally in this order.
    Data(Vec<Measurement>),
    /// The single measurement one of a board's declared protections
    /// watches.
    Protection(Measurement),
    /// A command sent to a board. Many orders take no parameters at all.
    Order(Vec<Measurement>),
    /// A free-text log line of this severity. Never carries measurement
    /// data — the severity is the only thing that tells one `Message`
    /// `PacketDef` apart from another.
    Message(MessageLevel),
}

impl PacketType {
    /// Every measurement this packet's type references, flattened — for
    /// code that doesn't care which type this is, just what measurements
    /// it touches.
    pub fn measurements(&self) -> &[Measurement] {
        match self {
            PacketType::Data(measurements) | PacketType::Order(measurements) => measurements,
            PacketType::Protection(measurement) => std::slice::from_ref(measurement),
            PacketType::Message(_) => &[],
        }
    }
}

/// The declaration of a single packet a board can send or receive, as
/// defined by the ADJ.
///
/// This is the *declaration* — see [`super::Packet`] for a decoded
/// instance actually sent or received over the wire.
#[derive(Debug, Clone, PartialEq)]
pub struct PacketDef {
    /// The packet's numeric ADJ id.
    pub id: AdjId,
    /// The board this packet belongs to. A `PacketDef` is always reached
    /// through its owning [`Board`] already, but carrying the id here too
    /// means anything holding just a `&PacketDef` (e.g. a lookup table
    /// indexed by [`AdjId`]) knows which board it is without a second,
    /// separate index back to it.
    pub board: BoardId,
    /// The human-readable name shown to the user.
    pub name: String,
    /// Whether this is data, order, protection or message — and the
    /// measurement shape specific to that type, if any.
    pub packet_type: PacketType,
}

/// A single board of the vehicle, as defined by the ADJ.
#[derive(Debug, Clone, PartialEq)]
pub struct Board {
    /// The board's unique id.
    pub id: BoardId,
    /// The board's name, e.g. `"BCU"`.
    pub name: String,
    /// The board's IP address, used to open its TCP/UDP connections.
    pub ip: IpAddr,
    /// The board's MAC address (ADJv3 spec, section 5).
    pub mac: MacAddress,
    /// The packets this board can send or receive, keyed by id — same
    /// reasoning as [`PodData::boards`], the ADJ gives this list no
    /// meaningful order either.
    pub packets: HashMap<AdjId, PacketDef>,
}

/// The whole vehicle, as described by the ADJ: every board and every
/// packet each one can send or receive.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PodData {
    /// Every board of the vehicle, keyed by its id — the ADJ doesn't give
    /// boards any meaningful order, so iterating this in some particular
    /// sequence is never something to rely on.
    pub boards: HashMap<BoardId, Board>,
}

impl PodData {
    /// The board's name as the ADJ declares it (`"HVSCU"`), or `None` if no
    /// board has that id.
    pub fn board_name(&self, id: BoardId) -> Option<&str> {
        self.boards.get(&id).map(|board| board.name.as_str())
    }

    /// Which board each IP address belongs to: every board's
    /// [`Board::ip`], pointing at its id.
    ///
    /// For whoever only knows where something came from, such as a
    /// datagram's sender. Two boards declaring the same IP would leave only
    /// one of them in the map; the ADJ gives every board its own.
    pub fn boards_by_ip(&self) -> HashMap<IpAddr, BoardId> {
        self.boards
            .values()
            .map(|board| (board.ip, board.id))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::MeasurementKind;

    fn sample_measurement() -> Measurement {
        Measurement {
            id: AdjId(3000),
            alias: "temperature_1".to_string(),
            name: "Temperature 1".to_string(),
            display_units: "ºC".to_string(),
            kind: MeasurementKind::Boolean,
            protections: vec![],
        }
    }

    #[test]
    fn an_empty_pod_data_has_no_boards() {
        let pod_data = PodData::default();
        assert!(pod_data.boards.is_empty());
    }

    #[test]
    fn a_board_groups_its_packets_and_their_measurements() {
        let board = Board {
            id: BoardId(1),
            name: "BCU".to_string(),
            ip: IpAddr::from([192, 168, 0, 10]),
            mac: MacAddress([0x00, 0x11, 0x22, 0x33, 0x44, 0x55]),
            packets: HashMap::from([(
                AdjId(1000),
                PacketDef {
                    id: AdjId(1000),
                    board: BoardId(1),
                    name: "bcu_data".to_string(),
                    packet_type: PacketType::Data(vec![sample_measurement()]),
                },
            )]),
        };

        assert_eq!(board.packets.len(), 1);
        let Some(packet) = board.packets.get(&AdjId(1000)) else {
            unreachable!("the packet we just inserted should be there");
        };
        let PacketType::Data(measurements) = &packet.packet_type else {
            unreachable!("packet should be Data");
        };
        assert_eq!(measurements.len(), 1);
        assert_eq!(board.mac.to_string(), "00:11:22:33:44:55");
    }

    fn two_boards() -> PodData {
        let board = |id: u16, name: &str, last_octet: u8| Board {
            id: BoardId(id),
            name: name.to_string(),
            ip: IpAddr::from([192, 168, 0, last_octet]),
            mac: MacAddress([0; 6]),
            packets: HashMap::new(),
        };
        PodData {
            boards: HashMap::from([
                (BoardId(1), board(1, "BCU", 10)),
                (BoardId(2), board(2, "VCU", 11)),
            ]),
        }
    }

    #[test]
    fn a_board_is_named_as_the_adj_declares_it() {
        let pod_data = two_boards();
        assert_eq!(pod_data.board_name(BoardId(2)), Some("VCU"));
        assert_eq!(pod_data.board_name(BoardId(9)), None);
    }

    #[test]
    fn every_board_ip_points_at_its_board() {
        let by_ip = two_boards().boards_by_ip();
        assert_eq!(by_ip.len(), 2);
        assert_eq!(
            by_ip.get(&IpAddr::from([192, 168, 0, 11])),
            Some(&BoardId(2))
        );
        assert_eq!(by_ip.get(&IpAddr::from([192, 168, 0, 99])), None);
    }
}
