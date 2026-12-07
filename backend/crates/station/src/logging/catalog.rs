//! Read-only ADJ lookups for input validation and CSV writing.
//!
//! Notifications carry board/packet IDs and decoded values. This catalog
//! resolves the labels and definitions needed to validate those notifications
//! and write CSV rows. The supplied `PodData` and protocol Index must describe
//! the same ADJ checkout that networking used to decode the packets.

use std::{collections::HashMap, sync::Arc};

use software_core::{
    model::{
        AdjId, Board, BoardId, Measurement, MessageLevel, OrderPacket, Packet, PacketDef,
        PacketType, PodData, Protection, Value,
    },
    net::Event,
    protocol::Index,
};

use crate::event::ToLogging;

use super::Error;

/// Keep ADJ labels to a single filename component on supported platforms.
pub(super) fn validate_name(name: &str) -> Result<(), Error> {
    if name.is_empty()
        || matches!(name, "." | "..")
        || name.ends_with(['.', ' '])
        || name
            .chars()
            .any(|c| c.is_control() || "/\\:*?\"<>|".contains(c))
    {
        return Err(Error::InvalidName(name.to_owned()));
    }
    Ok(())
}

/// Keeps the writer's definitions shared with the rest of the application.
/// Returned references borrow existing ADJ/Index entries; no packet metadata
/// needs to be copied into a separate logging record for every event.
#[derive(Debug)]
pub(super) struct Catalog {
    /// Vehicle boards and their display/filesystem names, shared with `net`
    /// and `event`.
    pod_data: Arc<PodData>,
    /// Packet definitions, including the synthesized shared message severities.
    index: Arc<Index>,
    /// (Board ID, measurement ID) -> (data packet ID, position in that packet).
    /// Store locators instead of self-references into the shared Index.
    measurements: HashMap<(BoardId, AdjId), (AdjId, usize)>,
}

impl Catalog {
    /// Build measurement locators once when the logging service is constructed.
    /// Only data measurements are eligible for the selected telemetry files;
    /// order parameters and protection definitions are resolved through Index.
    pub fn new(pod_data: Arc<PodData>, index: Arc<Index>) -> Self {
        let mut measurements = HashMap::new();
        for board in pod_data.boards.values() {
            for packet in board.packets.values() {
                if let PacketType::Data(fields) = &packet.packet_type {
                    for (position, measurement) in fields.iter().enumerate() {
                        // Decoded data values use the same positional ordering
                        // as this ADJ measurement list.
                        measurements.insert((board.id, measurement.id), (packet.id, position));
                    }
                }
            }
        }
        Self {
            pod_data,
            index,
            measurements,
        }
    }

    /// Resolve a notification's numeric board ID to its ADJ board definition.
    pub fn board(&self, id: BoardId) -> Result<&Board, Error> {
        self.pod_data.boards.get(&id).ok_or(Error::UnknownBoard(id))
    }

    /// Find a selectable measurement without scanning all boards and packets.
    /// The definition includes the textual alias used to name its CSV file.
    pub fn measurement(&self, board: BoardId, id: AdjId) -> Result<&Measurement, Error> {
        let &(packet, position) = self
            .measurements
            .get(&(board, id))
            .ok_or(Error::UnknownMeasurement { board, id })?;
        // Resolve through the same Index used for incoming data. A missing or
        // inconsistent locator is an error before session files are created.
        self.data(board, packet)?
            .get(position)
            .ok_or(Error::UnknownMeasurement { board, id })
    }

    /// Centralize packet existence and ownership checks for all typed lookups.
    fn definition(&self, board: BoardId, id: AdjId) -> Result<&PacketType, Error> {
        self.board(board)?;
        let packet = self.index.packet(id).ok_or(Error::UnknownPacket(id))?;
        // Message severities are shared by all boards (reserved BoardId(0)),
        // so their synthetic owner must not be compared with the sender board.
        // Every other packet must belong to the board named by its notification.
        if !matches!(packet.packet_type, PacketType::Message(_)) && packet.board != board {
            return Err(Error::PacketBoardMismatch { board, id });
        }
        Ok(&packet.packet_type)
    }

    /// Return the ordered definitions to zip with a decoded DataPacket's values.
    /// A known ID of another packet kind must not be interpreted as telemetry.
    pub fn data(&self, board: BoardId, id: AdjId) -> Result<&[Measurement], Error> {
        match self.definition(board, id)? {
            PacketType::Data(measurements) => Ok(measurements),
            _ => Err(Error::UnexpectedPacketType(id)),
        }
    }

    /// Resolve the watched measurement and the particular protection that fired.
    /// The CSV writer uses their static metadata alongside the packet's actual
    /// triggered value; the catalog does not recompute the board's decision.
    pub fn protection(
        &self,
        board: BoardId,
        id: AdjId,
    ) -> Result<(&Measurement, &Protection), Error> {
        let PacketType::Protection(measurement) = self.definition(board, id)? else {
            return Err(Error::UnexpectedPacketType(id));
        };
        // The wire ID combines the measurement ID with a protection position
        // in its high bits. Protection::id stores that position, not the full
        // compound ID, so compare against the extracted position.
        let protection = measurement
            .protections
            .iter()
            .find(|protection| protection.id.0 == u16::from(id.protection_position()))
            .ok_or(Error::UnknownPacket(id))?;
        Ok((measurement, protection))
    }

    /// Interpret a message's wire ID through its synthesized Index definition.
    /// The notification supplies the real sender board; the ID supplies severity.
    pub fn message_level(&self, board: BoardId, id: AdjId) -> Result<MessageLevel, Error> {
        match self.definition(board, id)? {
            PacketType::Message(level) => Ok(*level),
            _ => Err(Error::UnexpectedPacketType(id)),
        }
    }

    /// Resolve confirmed orders through the same Index as networking. Only the
    /// reserved broadcast fault has no ADJ definition.
    pub fn order(
        &self,
        board: Option<BoardId>,
        order: &OrderPacket,
    ) -> Result<Option<&PacketDef>, Error> {
        if board.is_none() && order.id == AdjId(0) {
            if !order.values.is_empty() {
                return Err(Error::MeasurementCount(order.id));
            }
            return Ok(None);
        }
        let definition = self
            .index
            .packet(order.id)
            .ok_or(Error::UnknownPacket(order.id))?;
        let PacketType::Order(fields) = &definition.packet_type else {
            return Err(Error::UnexpectedPacketType(order.id));
        };
        let board = board.unwrap_or(BoardId(0));
        self.board(board)?;
        if definition.board != board {
            return Err(Error::PacketBoardMismatch {
                board,
                id: order.id,
            });
        }
        if fields.len() != order.values.len() {
            return Err(Error::MeasurementCount(order.id));
        }
        // JSON has no NaN or infinity, so the parameters cell could not hold
        // it. A bad order is discarded; it is not a reason to stop recording.
        if order
            .values
            .iter()
            .any(|value| matches!(value, Value::Number(number) if !number.is_finite()))
        {
            return Err(Error::NonFiniteValue(order.id));
        }
        Ok(Some(definition))
    }

    /// Validate a received packet before writing any of its CSV rows.
    /// Connection notifications have no CSV row.
    /// `true` means the packet is structurally eligible for writing; measurement
    /// selection is applied separately by the CSV writer.
    pub fn validate(&self, incoming: &ToLogging) -> Result<bool, Error> {
        let notification = match incoming {
            ToLogging::OrderSent { board, order, .. } => {
                // Event confirms the packet was sent. Resolve its destination;
                // the broadcast fault has no single owner or ADJ packet entry.
                if let Some(board) = board {
                    validate_name(&self.board(*board)?.name)?;
                }
                self.order(*board, order)?;
                return Ok(true);
            }
            ToLogging::Received(notification) => notification,
        };
        // Board labels become directories or filenames, so validate the label
        // from the ADJ before it can reach a file writer.
        validate_name(&self.board(notification.board)?.name)?;
        match &notification.event {
            Event::Connected | Event::Disconnected => return Ok(false),
            Event::Received(Packet::Data(packet)) => {
                // Positional values must match the complete schema, even when
                // only some measurements are selected. Reject mismatches before
                // any rows from this packet can be written.
                if self.data(notification.board, packet.id)?.len() != packet.values.len() {
                    return Err(Error::MeasurementCount(packet.id));
                }
            }
            Event::Received(Packet::Protection(packet)) => {
                // Confirm both the measurement definition and protection slot.
                self.protection(notification.board, packet.id)?;
            }
            Event::Received(Packet::Message(packet)) => {
                self.message_level(notification.board, packet.id)?;
            }
            // Only OrderSent records outgoing orders; network reception is
            // not a confirmation that this backend sent an order.
            Event::Received(Packet::Order(_)) => return Ok(false),
        }
        Ok(true)
    }
}
