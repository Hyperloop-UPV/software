//! Task ownership for the optional HTTP/WebSocket logging test surface.
use software_core::{adj::Adj, model::OrderPacket, protocol::Index};
use station::{
    logging::{Logging, websocket::spawn_controls},
    websocket::{
        self,
        broker::{Broker, BrokerClient},
    },
};
use std::{io, sync::Arc, time::Duration};
use tokio::{net::TcpListener, sync::mpsc, task::JoinHandle};

#[derive(Debug)]
pub struct WebTest {
    pub client: BrokerClient,
    http: Option<JoinHandle<io::Result<()>>>,
    sockets: JoinHandle<Result<(), websocket::FrontendDisconnected>>,
    controls: JoinHandle<()>,
    broker: JoinHandle<()>,
}

impl WebTest {
    pub fn start(
        listener: TcpListener,
        adj: Arc<Adj>,
        index: Arc<Index>,
        orders: mpsc::Sender<OrderPacket>,
        logger: Arc<Logging>,
    ) -> Self {
        let (broker, client) = Broker::new();
        let (lost, disconnected) = mpsc::channel(8);
        let (commands, controls) = spawn_controls(
            logger,
            adj.clone(),
            index,
            orders,
            client.clone(),
            disconnected,
        );
        let (sender, sockets) = mpsc::channel(16);
        let http =
            tokio::spawn(
                async move { station::http::serve_logging_test(listener, &adj, sender).await },
            );
        // A two-second test deadline tolerates normal browser timer jitter.
        let sockets = tokio::spawn(websocket::run_logging_test(
            sockets,
            client.subscriber(),
            commands,
            Duration::from_secs(2),
            lost,
        ));
        let broker = tokio::spawn(broker.run());
        Self {
            client,
            http: Some(http),
            sockets,
            controls,
            broker,
        }
    }

    pub async fn failed(&mut self) -> io::Result<()> {
        let result = match self.http.as_mut() {
            Some(task) => task.await.map_err(io::Error::other),
            None => std::future::pending().await,
        };
        self.http.take();
        result?.and(Err(io::Error::other("logging test HTTP server stopped")))
    }

    /// Call after event/pipeline and logging finish, so final feedback remains
    /// available during their drains. Close the broker to join socket handlers.
    pub async fn shutdown(mut self) {
        if let Some(http) = self.http.take() {
            http.abort();
            let _ = http.await;
        }
        let _ = self.client.publish_logger(false.into()).await;
        self.controls.abort();
        let _ = self.controls.await;
        drop(self.client);
        let _ = self.broker.await;
        let _ = self.sockets.await;
    }
}
