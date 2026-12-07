//! Relays complete state snapshots and forwards message, protection and backend
//! message events.
//!
//! The broker neither merges nor batches: publishers decide what each snapshot
//! holds and when to send it. Each `watch` topic holds the latest snapshot and
//! may coalesce intermediate ones. Each event topic has its own bounded
//! `broadcast` backlog for live subscribers.

use crate::payload::{
    BackendMessage, ConnectionUpdate, DataUpdate, LoggerResponse, MessageUpdate, ProtectionUpdate,
    TopicPayload,
};
use tokio::sync::{broadcast, mpsc, watch};

pub use super::error::Error;

const EVENT_CAPACITY: usize = 128;

#[derive(Debug)]
enum Update {
    Connections(ConnectionUpdate),
    Logger(LoggerResponse),
    Data(DataUpdate),
    Message(MessageUpdate),
    Protection(ProtectionUpdate),
    BackendMessage(BackendMessage),
}

/// Owns the topic channels and relays incoming updates.
#[derive(Debug)]
pub struct Broker {
    updates: mpsc::Receiver<Update>,
    connections: watch::Sender<ConnectionUpdate>,
    logger: watch::Sender<LoggerResponse>,
    data: watch::Sender<DataUpdate>,
    messages: broadcast::Sender<MessageUpdate>,
    protections: broadcast::Sender<ProtectionUpdate>,
    backend_messages: broadcast::Sender<BackendMessage>,
}

/// Clonable access to publication. The broker runs while any client exists.
/// A successful publish means the update entered the broker's input queue.
#[derive(Debug, Clone)]
pub struct BrokerClient {
    updates: mpsc::Sender<Update>,
    subscriber: Subscriber,
}

/// Clonable access to subscriptions. Unlike `BrokerClient`, it does not keep
/// the broker running, so WebSocket sessions can end when the broker stops.
#[derive(Debug, Clone)]
pub struct Subscriber {
    connections: watch::Receiver<ConnectionUpdate>,
    logger: watch::Receiver<LoggerResponse>,
    data: watch::Receiver<DataUpdate>,
    // Weak handles let event channels close when the broker exits.
    messages: broadcast::WeakSender<MessageUpdate>,
    protections: broadcast::WeakSender<ProtectionUpdate>,
    backend_messages: broadcast::WeakSender<BackendMessage>,
}

impl Broker {
    /// Starts with empty state maps and a stopped logger.
    pub fn new() -> (Self, BrokerClient) {
        let (updates, receiver) = mpsc::channel(32);
        let (connections, state) = watch::channel(ConnectionUpdate::default());
        let (logger, recording) = watch::channel(LoggerResponse::default());
        let (data, telemetry) = watch::channel(DataUpdate::default());
        let (messages, _) = broadcast::channel(EVENT_CAPACITY);
        let (protections, _) = broadcast::channel(EVENT_CAPACITY);
        let (backend_messages, _) = broadcast::channel(EVENT_CAPACITY);
        let message_topic = messages.downgrade();
        let protection_topic = protections.downgrade();
        let backend_message_topic = backend_messages.downgrade();
        (
            Self {
                updates: receiver,
                connections,
                logger,
                data,
                messages,
                protections,
                backend_messages,
            },
            BrokerClient {
                updates,
                subscriber: Subscriber {
                    connections: state,
                    logger: recording,
                    data: telemetry,
                    messages: message_topic,
                    protections: protection_topic,
                    backend_messages: backend_message_topic,
                },
            },
        )
    }

    /// Relays updates in arrival order. After the last client drops, processes
    /// the queued updates and returns.
    pub async fn run(mut self) {
        tracing::debug!("broker started");
        while let Some(update) = self.updates.recv().await {
            tracing::trace!(topic = update.topic(), "broker publishing");
            match update {
                Update::Connections(connections) => {
                    self.connections.send_replace(connections);
                }
                Update::Logger(recording) => {
                    self.logger.send_replace(recording);
                }
                Update::Data(data) => {
                    self.data.send_replace(data);
                }
                // Zero subscribers is normal for a live event.
                // An event no session is subscribed to is not kept for later.
                Update::Message(message) => {
                    if self.messages.send(message).is_err() {
                        unheard(MessageUpdate::TOPIC);
                    }
                }
                Update::Protection(protection) => {
                    if self.protections.send(protection).is_err() {
                        unheard(ProtectionUpdate::TOPIC);
                    }
                }
                Update::BackendMessage(message) => {
                    if self.backend_messages.send(message).is_err() {
                        unheard(BackendMessage::TOPIC);
                    }
                }
            }
        }
        tracing::debug!("broker stopped: every publisher is gone");
    }
}

impl Update {
    /// The wire name of the topic this update is published on.
    fn topic(&self) -> &'static str {
        match self {
            Self::Connections(_) => ConnectionUpdate::TOPIC,
            Self::Logger(_) => LoggerResponse::TOPIC,
            Self::Data(_) => DataUpdate::TOPIC,
            Self::Message(_) => MessageUpdate::TOPIC,
            Self::Protection(_) => ProtectionUpdate::TOPIC,
            Self::BackendMessage(_) => BackendMessage::TOPIC,
        }
    }
}

/// Traces an event dropped because no session was subscribed to its topic.
fn unheard(topic: &'static str) {
    tracing::trace!(topic, "no session subscribed: event dropped");
}

impl BrokerClient {
    /// Queues the complete connection map, replacing the previous map. Waits
    /// if the input channel is full.
    pub async fn publish_connections(&self, connections: ConnectionUpdate) -> Result<(), Error> {
        self.publish(Update::Connections(connections)).await
    }

    /// Queues the actual logger state reported by the backend.
    pub async fn publish_logger(&self, recording: LoggerResponse) -> Result<(), Error> {
        self.publish(Update::Logger(recording)).await
    }

    /// Queues the complete telemetry map, replacing the previous map. Every
    /// call reaches the subscribers, so the publisher sets the update rate.
    pub async fn publish_data(&self, data: DataUpdate) -> Result<(), Error> {
        self.publish(Update::Data(data)).await
    }

    /// Queues a message for current subscribers.
    pub async fn publish_message(&self, message: MessageUpdate) -> Result<(), Error> {
        self.publish(Update::Message(message)).await
    }

    /// Queues a protection event for current subscribers.
    pub async fn publish_protection(&self, protection: ProtectionUpdate) -> Result<(), Error> {
        self.publish(Update::Protection(protection)).await
    }

    /// Queues a message from the backend itself for current subscribers.
    pub async fn publish_backend_message(&self, message: BackendMessage) -> Result<(), Error> {
        self.publish(Update::BackendMessage(message)).await
    }

    async fn publish(&self, update: Update) -> Result<(), Error> {
        self.updates
            .send(update)
            .await
            .map_err(|_| Error::BrokerClosed)
    }

    /// Returns a subscription handle that does not keep the broker running.
    pub fn subscriber(&self) -> Subscriber {
        self.subscriber.clone()
    }
}

impl Subscriber {
    /// Waits until the broker stops, after its last `BrokerClient` is dropped.
    pub async fn closed(&self) {
        // Every topic closes together when the broker exits; any one of them tells.
        let mut connections = self.connections.clone();
        while connections.changed().await.is_ok() {}
    }

    /// Subscribes to the complete connection map, starting at its current state.
    /// Read that state with `borrow_and_update()`, then wait on `changed()`.
    pub fn subscribe_connections(&self) -> watch::Receiver<ConnectionUpdate> {
        subscribe(&self.connections)
    }

    /// Subscribes to the actual recording state, initially `false`.
    pub fn subscribe_logger(&self) -> watch::Receiver<LoggerResponse> {
        subscribe(&self.logger)
    }

    /// Subscribes to the complete telemetry map, initially empty.
    pub fn subscribe_data(&self) -> watch::Receiver<DataUpdate> {
        subscribe(&self.data)
    }

    /// Subscribes to future messages.
    pub fn subscribe_messages(&self) -> Result<broadcast::Receiver<MessageUpdate>, Error> {
        let sender = self.messages.upgrade().ok_or(Error::BrokerClosed)?;
        Ok(sender.subscribe())
    }

    /// Subscribes to future protection events.
    pub fn subscribe_protections(&self) -> Result<broadcast::Receiver<ProtectionUpdate>, Error> {
        let sender = self.protections.upgrade().ok_or(Error::BrokerClosed)?;
        Ok(sender.subscribe())
    }

    /// Subscribes to future messages from the backend itself.
    pub fn subscribe_backend_messages(&self) -> Result<broadcast::Receiver<BackendMessage>, Error> {
        let sender = self.backend_messages.upgrade().ok_or(Error::BrokerClosed)?;
        Ok(sender.subscribe())
    }
}

fn subscribe<T>(state: &watch::Receiver<T>) -> watch::Receiver<T> {
    let mut receiver = state.clone();
    // Callers read the initial snapshot directly. `changed()` then waits for a newer one.
    receiver.borrow_and_update();
    receiver
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::time::{Instant, timeout};

    use software_core::model::AdjId;

    use super::*;
    use crate::payload::{Connection, DataPacketUpdate};

    #[tokio::test]
    async fn subscribers_receive_complete_state_and_late_subscribers_start_current()
    -> Result<(), Box<dyn std::error::Error>> {
        let (broker, client) = Broker::new();
        let publisher = client.clone();
        let mut first = client.subscriber().subscribe_connections();
        let mut second = client.subscriber().subscribe_connections();
        assert!(first.borrow_and_update().0.is_empty());
        assert!(second.borrow_and_update().0.is_empty());
        let worker = tokio::spawn(broker.run());

        let snapshots = [
            connections(&[("LCU", true)]),
            connections(&[("LCU", true), ("HVBMS", true)]),
            // A board missing from the snapshot is no longer published.
            connections(&[("HVBMS", false)]),
        ];
        for snapshot in &snapshots {
            publisher.publish_connections(snapshot.clone()).await?;
            timeout(Duration::from_secs(1), first.changed()).await??;
            timeout(Duration::from_secs(1), second.changed()).await??;
            assert_eq!(*first.borrow_and_update(), *snapshot);
            assert_eq!(*second.borrow_and_update(), *snapshot);
        }

        let mut late = client.subscriber().subscribe_connections();
        assert!(!late.has_changed()?);
        assert_eq!(*late.borrow_and_update(), snapshots[2]);

        drop(publisher);
        drop(client);
        timeout(Duration::from_secs(1), worker).await??;
        assert!(late.changed().await.is_err());
        Ok(())
    }

    #[tokio::test]
    async fn publication_fails_when_broker_is_closed() {
        let (broker, client) = Broker::new();
        drop(broker);
        assert!(matches!(
            client
                .publish_connections(ConnectionUpdate::default())
                .await,
            Err(Error::BrokerClosed)
        ));
        assert!(matches!(
            client.publish_logger(LoggerResponse(true)).await,
            Err(Error::BrokerClosed)
        ));
        assert!(matches!(
            client.publish_data(DataUpdate::default()).await,
            Err(Error::BrokerClosed)
        ));
        assert!(matches!(
            client.publish_protection(protection(AdjId(1))).await,
            Err(Error::BrokerClosed)
        ));
        assert!(matches!(
            client
                .publish_backend_message(backend_message("lost"))
                .await,
            Err(Error::BrokerClosed)
        ));
    }

    #[tokio::test]
    async fn events_reach_current_subscribers_in_order() -> Result<(), Box<dyn std::error::Error>> {
        let (broker, client) = Broker::new();
        let mut early = client.subscriber().subscribe_protections()?;
        let worker = tokio::spawn(broker.run());

        client.publish_protection(protection(AdjId(1))).await?;
        client.publish_protection(protection(AdjId(2))).await?;
        assert_eq!(
            timeout(Duration::from_secs(1), early.recv()).await??,
            protection(AdjId(1))
        );
        assert_eq!(
            timeout(Duration::from_secs(1), early.recv()).await??,
            protection(AdjId(2))
        );

        // A late subscriber starts with the next event, not the earlier ones.
        let mut late = client.subscriber().subscribe_protections()?;
        client.publish_protection(protection(AdjId(3))).await?;
        assert_eq!(
            timeout(Duration::from_secs(1), late.recv()).await??,
            protection(AdjId(3))
        );
        assert_eq!(
            timeout(Duration::from_secs(1), early.recv()).await??,
            protection(AdjId(3))
        );

        drop(client);
        timeout(Duration::from_secs(1), worker).await??;
        Ok(())
    }

    #[tokio::test]
    async fn backend_messages_reach_only_their_own_subscribers_in_order()
    -> Result<(), Box<dyn std::error::Error>> {
        let (broker, client) = Broker::new();
        let mut backend = client.subscriber().subscribe_backend_messages()?;
        let mut boards = client.subscriber().subscribe_messages()?;
        let worker = tokio::spawn(broker.run());

        client
            .publish_backend_message(backend_message("first"))
            .await?;
        client
            .publish_backend_message(backend_message("second"))
            .await?;
        assert_eq!(
            timeout(Duration::from_secs(1), backend.recv()).await??,
            backend_message("first")
        );
        assert_eq!(
            timeout(Duration::from_secs(1), backend.recv()).await??,
            backend_message("second")
        );

        drop(client);
        timeout(Duration::from_secs(1), worker).await??;
        // Board messages are a separate topic: they got nothing.
        assert!(matches!(
            boards.recv().await,
            Err(broadcast::error::RecvError::Closed)
        ));
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn telemetry_is_relayed_as_published_without_batching_or_merging()
    -> Result<(), Box<dyn std::error::Error>> {
        let (broker, client) = Broker::new();
        let mut data = client.subscriber().subscribe_data();
        assert!(data.borrow_and_update().0.is_empty());
        let worker = tokio::spawn(broker.run());
        let start = Instant::now();

        let first = telemetry(&[packet(AdjId(1000), 1), packet(AdjId(2000), 1)]);
        client.publish_data(first.clone()).await?;
        timeout(Duration::from_secs(1), data.changed()).await??;
        // The paused clock only moves when every task waits on a timer, so a
        // batching period would have advanced it.
        assert_eq!(Instant::now(), start);
        assert_eq!(*data.borrow_and_update(), first);

        // Packet 1000 is missing from the next snapshot, so it is no longer published.
        let second = telemetry(&[packet(AdjId(2000), 2)]);
        client.publish_data(second.clone()).await?;
        timeout(Duration::from_secs(1), data.changed()).await??;
        assert_eq!(Instant::now(), start);
        assert_eq!(*data.borrow_and_update(), second);

        let late = client.subscriber().subscribe_data();
        assert_eq!(*late.borrow(), second);
        assert!(!late.has_changed()?);

        drop(client);
        timeout(Duration::from_secs(1), worker).await??;
        Ok(())
    }

    #[tokio::test]
    async fn logger_keeps_the_current_state_for_late_subscribers()
    -> Result<(), Box<dyn std::error::Error>> {
        let (broker, client) = Broker::new();
        let mut logger = client.subscriber().subscribe_logger();
        assert!(!logger.borrow_and_update().0);
        let worker = tokio::spawn(broker.run());

        client.publish_logger(LoggerResponse(true)).await?;
        timeout(Duration::from_secs(1), logger.changed()).await??;
        assert!(logger.borrow_and_update().0);
        let late = client.subscriber().subscribe_logger();
        assert!(late.borrow().0);
        assert!(!late.has_changed()?);

        drop(client);
        timeout(Duration::from_secs(1), worker).await??;
        Ok(())
    }

    #[tokio::test]
    async fn broker_drains_queued_updates_before_stopping() -> Result<(), Box<dyn std::error::Error>>
    {
        let (broker, client) = Broker::new();
        let state = client.subscriber().subscribe_connections();
        client
            .publish_connections(connections(&[("LCU", true)]))
            .await?;
        let logger = client.subscriber().subscribe_logger();
        client.publish_logger(LoggerResponse(true)).await?;
        let data = client.subscriber().subscribe_data();
        client
            .publish_data(telemetry(&[packet(AdjId(1000), 1)]))
            .await?;
        drop(client);

        timeout(Duration::from_secs(1), broker.run()).await?;
        assert!(state.borrow().0["LCU"].is_connected);
        assert!(logger.borrow().0);
        assert_eq!(data.borrow().0[&AdjId(1000)].count, 1);
        Ok(())
    }

    #[tokio::test]
    async fn subscribers_do_not_keep_the_broker_running() -> Result<(), Box<dyn std::error::Error>>
    {
        let (broker, client) = Broker::new();
        let subscriber = client.subscriber();
        let worker = tokio::spawn(broker.run());
        let closed = tokio::spawn({
            let subscriber = subscriber.clone();
            async move { subscriber.closed().await }
        });

        // Publish once so `closed` also has to skip a state change.
        client
            .publish_connections(connections(&[("LCU", true)]))
            .await?;
        drop(client);
        timeout(Duration::from_secs(1), worker).await??;
        timeout(Duration::from_secs(1), closed).await??;
        assert!(matches!(
            subscriber.subscribe_messages(),
            Err(Error::BrokerClosed)
        ));
        Ok(())
    }

    fn connections(boards: &[(&str, bool)]) -> ConnectionUpdate {
        ConnectionUpdate(
            boards
                .iter()
                .map(|&(name, is_connected)| {
                    (
                        name.to_owned(),
                        Connection {
                            name: name.to_owned(),
                            is_connected,
                        },
                    )
                })
                .collect(),
        )
    }

    fn telemetry(packets: &[DataPacketUpdate]) -> DataUpdate {
        DataUpdate(
            packets
                .iter()
                .map(|packet| (packet.id, packet.clone()))
                .collect(),
        )
    }

    fn protection(id: AdjId) -> ProtectionUpdate {
        ProtectionUpdate {
            id,
            value: software_core::model::Value::Number(1.0),
            timestamp: crate::payload::MessageTimestamp {
                second: 6,
                minute: 30,
                hour: 12,
                day: 24,
                month: 11,
                year: 2026,
            },
        }
    }

    fn backend_message(text: &str) -> BackendMessage {
        BackendMessage {
            kind: software_core::model::MessageLevel::Warning,
            board: None,
            text: text.into(),
            timestamp: crate::payload::MessageTimestamp {
                second: 6,
                minute: 30,
                hour: 12,
                day: 24,
                month: 11,
                year: 2026,
            },
        }
    }

    fn packet(id: AdjId, count: u64) -> DataPacketUpdate {
        DataPacketUpdate {
            id,
            count,
            cycle_time: 100_000_000,
            measurement_updates: Default::default(),
        }
    }
}
