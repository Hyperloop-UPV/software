use std::future::pending;

use axum::extract::ws::{Message as Frame, WebSocket};
use futures_util::{SinkExt, stream::SplitSink};
use tokio::sync::{broadcast, mpsc, watch};

use super::{error::Error, receiver::SubscriptionChange};
use crate::payload::TopicPayload;

/// Sends subscribed state snapshots and events over the socket.
pub(super) async fn run(
    write: &mut SplitSink<WebSocket, Frame>,
    mut subscriptions: mpsc::Receiver<SubscriptionChange>,
) -> Result<(), Error> {
    let (mut connections, mut logger, mut data) = (None, None, None);
    let (mut messages, mut protections, mut backend_messages) = (None, None, None);
    loop {
        let frame = tokio::select! {
            // Apply subscription changes first, then give ready protection events
            // priority, then the backend's own messages.
            biased;
            change = subscriptions.recv() => {
                let Some(change) = change else { return Ok(()); };
                let snapshot = match change {
                    SubscriptionChange::Connections(next) => subscribe_state(&mut connections, next)?,
                    SubscriptionChange::Logger(next) => subscribe_state(&mut logger, next)?,
                    SubscriptionChange::Data(next) => subscribe_state(&mut data, next)?,
                    SubscriptionChange::Messages(next) => { messages = next; None }
                    SubscriptionChange::Protections(next) => { protections = next; None }
                    SubscriptionChange::BackendMessages(next) => { backend_messages = next; None }
                };
                let Some(snapshot) = snapshot else { continue; };
                snapshot
            }
            next = next_event(&mut protections) => next?,
            next = next_event(&mut backend_messages) => next?,
            next = next_event(&mut messages) => next?,
            next = next_state(&mut connections) => next?,
            next = next_state(&mut logger) => next?,
            next = next_state(&mut data) => next?,
        };
        write.send(frame).await?;
    }
}

/// Installs a subscription and builds its initial snapshot, or drops it on unsubscribe.
fn subscribe_state<T: TopicPayload>(
    state: &mut Option<watch::Receiver<T>>,
    subscription: Option<watch::Receiver<T>>,
) -> Result<Option<Frame>, Error> {
    *state = subscription;
    state.as_mut().map(state_frame).transpose()
}

async fn next_state<T: TopicPayload>(
    state: &mut Option<watch::Receiver<T>>,
) -> Result<Frame, Error> {
    let Some(state) = state else {
        // A disabled topic stays idle while select polls other branches.
        return pending().await;
    };
    state.changed().await.map_err(|_| Error::BrokerClosed)?;
    state_frame(state)
}

fn state_frame<T: TopicPayload>(state: &mut watch::Receiver<T>) -> Result<Frame, Error> {
    // Build an owned frame so the watch borrow ends before the socket write awaits.
    encode(&*state.borrow_and_update())
}

async fn next_event<T: Clone + TopicPayload>(
    events: &mut Option<broadcast::Receiver<T>>,
) -> Result<Frame, Error> {
    let Some(events) = events else {
        return pending().await;
    };
    let event = events.recv().await.map_err(|error| match error {
        broadcast::error::RecvError::Closed => Error::BrokerClosed,
        broadcast::error::RecvError::Lagged(missed) => Error::EventLagged {
            topic: T::TOPIC,
            missed,
        },
    })?;
    encode(&event)
}

fn encode(payload: &impl TopicPayload) -> Result<Frame, Error> {
    Ok(Frame::Text(payload.to_message()?.into()))
}

#[cfg(test)]
mod tests {
    use futures_util::FutureExt;
    use serde::Serialize;
    use serde_json::json;

    use super::*;
    use crate::payload::LoggerResponse;
    use crate::websocket::WsMessage;

    fn decode(frame: &Frame) -> Result<WsMessage, Box<dyn std::error::Error>> {
        Ok(serde_json::from_str(frame.to_text()?)?)
    }

    #[tokio::test]
    async fn state_subscription_sends_the_current_snapshot_then_only_the_latest()
    -> Result<(), Box<dyn std::error::Error>> {
        let (publisher, receiver) = watch::channel(LoggerResponse(false));
        let mut state = None;

        let initial = subscribe_state(&mut state, Some(receiver))?.ok_or("no initial snapshot")?;
        let initial = decode(&initial)?;
        assert_eq!(initial.topic, LoggerResponse::TOPIC);
        assert_eq!(initial.payload, json!(false));

        // Two updates before the writer reads: only the latest is sent.
        publisher.send_replace(LoggerResponse(true));
        publisher.send_replace(LoggerResponse(false));
        assert_eq!(
            decode(&next_state(&mut state).await?)?.payload,
            json!(false)
        );
        assert!(next_state(&mut state).now_or_never().is_none());

        // After unsubscribing, updates are no longer sent.
        assert!(subscribe_state(&mut state, None)?.is_none());
        publisher.send_replace(LoggerResponse(true));
        assert!(next_state(&mut state).now_or_never().is_none());
        Ok(())
    }

    #[tokio::test]
    async fn a_closed_state_topic_ends_the_writer() {
        let (publisher, receiver) = watch::channel(LoggerResponse(false));
        let mut state = Some(receiver);
        drop(publisher);
        assert!(matches!(
            next_state(&mut state).await,
            Err(Error::BrokerClosed)
        ));
    }

    /// An event payload with a topic of its own, so the test stays independent of real topics.
    #[derive(Debug, Clone, Serialize)]
    struct Count(u32);

    impl TopicPayload for Count {
        const TOPIC: &'static str = "test/count";
    }

    #[tokio::test]
    async fn lagged_event_receiver_reports_its_loss_without_affecting_another_subscriber()
    -> Result<(), Box<dyn std::error::Error>> {
        let (events, stalled) = broadcast::channel(2);
        let mut stalled = Some(stalled);
        let mut current = Some(events.subscribe());

        for count in 1..=3 {
            events.send(Count(count))?;
            let frame = next_event(&mut current).await?;
            let message: WsMessage = serde_json::from_str(frame.to_text()?)?;
            assert_eq!(message.topic, Count::TOPIC);
            assert_eq!(message.payload, count);
        }

        assert!(matches!(
            next_event(&mut stalled).await,
            Err(Error::EventLagged {
                topic: Count::TOPIC,
                missed: 1
            })
        ));
        drop(stalled);
        events.send(Count(4))?;
        let frame = next_event(&mut current).await?;
        let message: WsMessage = serde_json::from_str(frame.to_text()?)?;
        assert_eq!(message.payload, 4);
        Ok(())
    }
}
