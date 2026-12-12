//! What each error means: the decision table of the README's "Errors"
//! section, as functions that keep no state, so it can be tested on its own.

use std::error::Error;
use std::net::IpAddr;

use software_core::model::{AdjId, BoardId, MessageLevel, Packet, PacketType, Severity};
use software_core::net::{self, Event, tcp, udp::UdpError};
use software_core::protocol::Index;

use super::NoticeKind;

/// What the routing loop does about an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    /// Procedure 3: show it, send the fault, stop.
    Fatal,
    /// A board sent a fault: show the first one from that board, forward
    /// it to the others if configured, keep running.
    BoardFault,
    /// Procedure 2: show it, keep running.
    Show,
    /// Procedure 1: only written to the trace; not shown, keep running.
    Silent,
}

/// Decides what a `net` error means. `is_fatal()` is not consulted: the
/// decision is `event`'s, and it is made here, from the error itself.
pub(super) fn classify(error: &net::Error) -> Action {
    match error {
        net::Error::Udp(error) => match error {
            // Nothing corrupts a datagram in flight, so any decode failure
            // means the loaded ADJ does not match the firmware, whatever the
            // variant: an unknown id, a truncated datagram, an enum value out
            // of range.
            UdpError::Decode { .. } => Action::Fatal,
            // The socket is gone: every board's telemetry at once.
            UdpError::Recv { .. } => Action::Fatal,
            UdpError::Fault { .. } => Action::BoardFault,
            // Never reaches the error queue (binding happens before the task
            // starts). If it ever did, there would be no telemetry at all.
            UdpError::Bind { .. } => Action::Fatal,
            UdpError::Timeout { .. } => Action::Fatal,
        },
        net::Error::Tcp(error) => match error {
            tcp::TcpError::Fault { .. } => Action::BoardFault,
            tcp::TcpError::Decode { .. } => Action::Fatal,
            // A board not up yet: what the reconnection backoff is for.
            tcp::TcpError::Connect { .. } | tcp::TcpError::Read { .. } => Action::Silent,
            tcp::TcpError::Write { .. } => Action::Show,
            // The orders worker already shows OrderFailed from the direct result.
            tcp::TcpError::Send { .. } => Action::Silent,
        },
    }
}

/// Decides what a [`super::Notice`] from a station module means: whatever
/// the module that sent it says.
pub(super) fn for_notice(kind: NoticeKind) -> Action {
    match kind {
        NoticeKind::Fatal => Action::Fatal,
        NoticeKind::Info | NoticeKind::Warning => Action::Show,
        NoticeKind::Silent => Action::Silent,
    }
}

/// Whether a notification is a board saying it is in fault: a protection the
/// ADJ declares with severity `Fault`, or a message of level `Fault` or
/// `Panic`. Either one is sent to every board when `propagate_fault` is on.
///
/// Only protections and messages are looked up, so the telemetry that makes
/// up nearly all the traffic costs one `match` and nothing else.
pub(super) fn is_board_fault(event: &Event, index: &Index) -> bool {
    match event {
        Event::Received(Packet::Protection(protection)) => {
            protection_is_fault(protection.id, index)
        }
        Event::Received(Packet::Message(message)) => matches!(
            index.packet(message.id).map(|def| &def.packet_type),
            Some(PacketType::Message(
                MessageLevel::Fault | MessageLevel::Panic
            ))
        ),
        _ => false,
    }
}

/// Whether the protection a board reported under `id` is declared with
/// severity `Fault`. The compound id leads to the watched measurement, and
/// its position (the high 3 bits) to which of that measurement's protections
/// triggered.
fn protection_is_fault(id: AdjId, index: &Index) -> bool {
    let Some(PacketType::Protection(measurement)) = index.packet(id).map(|def| &def.packet_type)
    else {
        return false;
    };
    let position = AdjId(u16::from(id.protection_position()));
    measurement
        .protections
        .iter()
        .any(|protection| protection.id == position && protection.severity == Severity::Fault)
}

/// Where an error comes from, as far as the error itself says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Source {
    /// The board, when the error names it: TCP errors always do, UDP errors
    /// when the address belongs to a board.
    pub(super) board: Option<BoardId>,
    /// The address a datagram came from (UDP errors about one datagram).
    pub(super) ip: Option<IpAddr>,
}

/// Reads [`Source`] off an error.
pub(super) fn source(error: &net::Error) -> Source {
    match error {
        net::Error::Udp(error) => match error {
            UdpError::Decode { from, board, .. } | UdpError::Fault { from, board } => Source {
                board: *board,
                ip: Some(from.ip()),
            },
            UdpError::Timeout { board } => Source {
                board: Some(*board),
                ip: None,
            },
            UdpError::Recv { .. } | UdpError::Bind { .. } => Source {
                board: None,
                ip: None,
            },
        },
        net::Error::Tcp(error) => match error {
            tcp::TcpError::Fault { board }
            | tcp::TcpError::Connect { board, .. }
            | tcp::TcpError::Decode { board, .. }
            | tcp::TcpError::Read { board, .. }
            | tcp::TcpError::Write { board, .. }
            | tcp::TcpError::Send { board, .. } => Source {
                board: Some(*board),
                ip: None,
            },
        },
    }
}

/// The error with all its causes: "could not X: because Y: because Z".
///
/// Some errors already include their cause in their own message and others
/// do not, so a cause that already appears is not repeated.
pub fn full_message(error: &dyn Error) -> String {
    let mut message = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let text = cause.to_string();
        if !message.contains(&text) {
            message.push_str(": ");
            message.push_str(&text);
        }
        source = cause.source();
    }
    message
}

/// An ADJ with what [`is_board_fault`] looks at, for this file's tests and the
/// routing loop's: board 1 watches measurement 3000 with two protections,
/// position 1 a `Fault` and position 2 a `Warning`; message ids 2, 3, 4 and 5
/// are `Fault`, `Panic`, `Warning` and `Info`.
#[cfg(test)]
pub(super) fn index_with_faults() -> Index {
    use software_core::model::{
        Board, MacAddress, Measurement, MeasurementKind, PacketDef, PodData, Protection,
        ProtectionKind,
    };
    use std::collections::HashMap;
    use std::time::Duration;

    let protection = |slot: u16, severity| Protection {
        id: AdjId(slot),
        kind: ProtectionKind::Above { limit: 1.0 },
        severity,
        time: Duration::ZERO,
    };
    let measurement = Measurement {
        id: AdjId(3000),
        alias: "temperature".to_string(),
        name: "Temperature".to_string(),
        display_units: "ºC".to_string(),
        kind: MeasurementKind::Boolean,
        protections: vec![
            protection(1, Severity::Fault),
            protection(2, Severity::Warning),
        ],
    };
    let packets = [1, 2].map(|slot| {
        let id = protection_id(slot);
        let def = PacketDef {
            id,
            board: BoardId(1),
            name: format!("temperature_protection_{slot}"),
            packet_type: PacketType::Protection(measurement.clone()),
        };
        (id, def)
    });
    let board = Board {
        id: BoardId(1),
        name: "PCU".to_string(),
        ip: IpAddr::from([127, 0, 0, 7]),
        mac: MacAddress([0; 6]),
        packets: HashMap::from(packets),
    };
    let pod_data = PodData {
        boards: HashMap::from([(board.id, board)]),
    };
    let levels = HashMap::from([
        (AdjId(2), MessageLevel::Fault),
        (AdjId(3), MessageLevel::Panic),
        (AdjId(4), MessageLevel::Warning),
        (AdjId(5), MessageLevel::Info),
    ]);
    Index::new(&pod_data, Some(&levels))
}

/// The compound id of measurement 3000's protection at `slot`, as a board
/// sends it.
#[cfg(test)]
fn protection_id(slot: u16) -> AdjId {
    AdjId((slot << 13) | 3000)
}

/// A board reporting that measurement 3000's protection at `slot` triggered.
#[cfg(test)]
pub(super) fn protection_triggered(slot: u16) -> Event {
    use software_core::model::{ProtectionPacket, ShortTimestamp, Value};
    Event::Received(Packet::Protection(ProtectionPacket {
        id: protection_id(slot),
        timestamp: ShortTimestamp {
            hour: 12,
            minute: 0,
            second: 0,
            subsecond: 0,
        },
        value: Value::Bool(true),
    }))
}

/// A board sending a message under message id `id`.
#[cfg(test)]
pub(super) fn message_sent(id: u16) -> Event {
    use software_core::model::{MessagePacket, ShortTimestamp};
    Event::Received(Packet::Message(MessagePacket {
        id: AdjId(id),
        timestamp: ShortTimestamp {
            hour: 12,
            minute: 0,
            second: 0,
            subsecond: 0,
        },
        origin: "main.c".to_string(),
        message: "something happened".to_string(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use software_core::model::DataPacket;
    use software_core::protocol::DecodeError;
    use std::net::SocketAddr;

    #[test]
    fn a_protection_declared_as_a_fault_is_a_board_fault() {
        let index = index_with_faults();
        assert!(is_board_fault(&protection_triggered(1), &index));
        assert!(
            !is_board_fault(&protection_triggered(2), &index),
            "a warning is not"
        );
    }

    #[test]
    fn fault_and_panic_messages_are_board_faults() {
        let index = index_with_faults();
        assert!(is_board_fault(&message_sent(2), &index), "fault");
        assert!(is_board_fault(&message_sent(3), &index), "panic");
        assert!(!is_board_fault(&message_sent(4), &index), "warning");
        assert!(!is_board_fault(&message_sent(5), &index), "info");
    }

    #[test]
    fn telemetry_and_connections_are_never_board_faults() {
        let index = index_with_faults();
        let data = Event::Received(Packet::Data(DataPacket::new(AdjId(1000), vec![])));
        assert!(!is_board_fault(&data, &index));
        assert!(!is_board_fault(&Event::Connected, &index));
    }

    fn from() -> SocketAddr {
        SocketAddr::new(IpAddr::from([127, 0, 0, 7]), 50400)
    }

    fn io_error() -> std::io::Error {
        std::io::Error::from(std::io::ErrorKind::ConnectionReset)
    }

    fn udp(error: UdpError) -> net::Error {
        net::Error::Udp(error)
    }

    fn tcp(error: tcp::TcpError) -> net::Error {
        net::Error::Tcp(error)
    }

    #[test]
    fn every_udp_decode_error_is_fatal_not_only_an_unknown_id() {
        for source in [
            DecodeError::UnknownId(AdjId(9999)),
            DecodeError::UnexpectedEof,
            DecodeError::InvalidEnumValue {
                index: 7,
                options: 2,
            },
        ] {
            let error = udp(UdpError::Decode {
                from: from(),
                board: None,
                source,
            });
            assert_eq!(classify(&error), Action::Fatal, "{error}");
        }
    }

    #[test]
    fn udp_receive_failures_are_fatal() {
        for error in [
            UdpError::Recv { source: io_error() },
            UdpError::Timeout { board: BoardId(7) },
        ] {
            assert_eq!(classify(&udp(error)), Action::Fatal);
        }
    }

    #[test]
    fn a_fault_from_a_board_does_not_stop_the_backend() {
        let error = udp(UdpError::Fault {
            from: from(),
            board: Some(BoardId(7)),
        });
        assert_eq!(classify(&error), Action::BoardFault);
        let error = tcp(tcp::TcpError::Fault { board: BoardId(7) });
        assert_eq!(classify(&error), Action::BoardFault);
        assert_eq!(
            source(&error),
            Source {
                board: Some(BoardId(7)),
                ip: None
            }
        );
    }

    #[test]
    fn tcp_errors_follow_the_three_procedures() {
        let decode = tcp(tcp::TcpError::Decode {
            board: BoardId(3),
            source: DecodeError::UnknownId(AdjId(9999)),
        });
        let connect = tcp(tcp::TcpError::Connect {
            board: BoardId(3),
            source: io_error(),
        });
        let write = tcp(tcp::TcpError::Write {
            board: BoardId(3),
            source: io_error(),
        });

        assert_eq!(classify(&decode), Action::Fatal);
        assert_eq!(classify(&connect), Action::Silent);
        assert_eq!(classify(&write), Action::Show);
        let read = tcp(tcp::TcpError::Read {
            board: BoardId(3),
            source: io_error(),
        });
        let send = tcp(tcp::TcpError::Send {
            board: BoardId(3),
            order: AdjId(600),
            source: std::sync::Arc::new(io_error()),
        });
        assert_eq!(classify(&read), Action::Silent);
        assert_eq!(classify(&send), Action::Silent);
        for error in [&read, &send] {
            assert_eq!(
                source(error),
                Source {
                    board: Some(BoardId(3)),
                    ip: None
                }
            );
        }
    }

    #[test]
    fn a_notice_means_what_its_module_says() {
        assert_eq!(for_notice(NoticeKind::Fatal), Action::Fatal);
        assert_eq!(for_notice(NoticeKind::Info), Action::Show);
        assert_eq!(for_notice(NoticeKind::Warning), Action::Show);
        assert_eq!(for_notice(NoticeKind::Silent), Action::Silent);
    }

    #[test]
    fn udp_errors_carry_an_address_and_maybe_a_board_and_tcp_errors_a_board() {
        let fault = udp(UdpError::Fault {
            from: from(),
            board: Some(BoardId(7)),
        });
        assert_eq!(
            source(&fault),
            Source {
                board: Some(BoardId(7)),
                ip: Some(from().ip())
            }
        );

        // An address that belongs to no board keeps the address only.
        let stranger = udp(UdpError::Fault {
            from: from(),
            board: None,
        });
        assert_eq!(
            source(&stranger),
            Source {
                board: None,
                ip: Some(from().ip())
            }
        );

        let recv = udp(UdpError::Recv { source: io_error() });
        assert_eq!(
            source(&recv),
            Source {
                board: None,
                ip: None
            }
        );

        let timed_out = udp(UdpError::Timeout { board: BoardId(7) });
        assert_eq!(
            source(&timed_out),
            Source {
                board: Some(BoardId(7)),
                ip: None
            }
        );

        let write = tcp(tcp::TcpError::Write {
            board: BoardId(3),
            source: io_error(),
        });
        assert_eq!(
            source(&write),
            Source {
                board: Some(BoardId(3)),
                ip: None
            }
        );
    }

    #[test]
    fn the_full_message_carries_every_cause_once() {
        let error = udp(UdpError::Decode {
            from: from(),
            board: None,
            source: DecodeError::UnknownId(AdjId(9999)),
        });

        let message = full_message(&error);
        assert!(message.contains("127.0.0.7:50400"), "{message}");
        assert!(message.contains("unknown packet id"), "{message}");
        assert_eq!(message.matches("unknown packet id").count(), 1);
    }
}
